//! Program-bus streaming: MP3 (LAME) or Ogg Opus to Icecast / LibreTime harbor.
//!
//! One worker thread per go-live, with its own current-thread tokio runtime. It only
//! touches the consumer side of the Program `rtrb` ring, so the audio callback never
//! waits on the network. Going live is always an explicit `start`.

mod encode;
mod icecast;
pub mod record;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;
use tokio::time::timeout;

use crate::clock::Clock;
use icecast::Fail;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    LibretimeMain,
    LibretimeShow,
    Icecast,
}

impl StreamKind {
    /// Liquidsoap harbor inputs (LibreTime): legacy SOURCE first, title at connect only.
    fn harbor(self) -> bool {
        self != StreamKind::Icecast
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamFormat {
    Mp3,
    Opus,
}

/// A stream profile without its secret (the password is passed to `start` separately).
#[derive(Clone, Debug, PartialEq)]
pub struct StreamConfig {
    pub kind: StreamKind,
    pub host: String,
    pub port: u16,
    pub mount: String,
    /// Empty means `source`.
    pub user: String,
    pub tls: bool,
    pub format: StreamFormat,
    /// kbps. MP3: a LAME CBR rate 64-320. Opus: 32-256.
    pub bitrate: u32,
    /// MP3: 44100 or 48000. Opus always encodes at 48000.
    pub sample_rate: u32,
    pub channels: u8,
    pub name: String,
    pub description: String,
    pub genre: String,
    pub public: bool,
}

const MP3_KBPS: [u32; 10] = [64, 80, 96, 112, 128, 160, 192, 224, 256, 320];

impl StreamConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.host.trim().is_empty() || self.port == 0 {
            return Err("host and port are required".into());
        }
        if !matches!(self.channels, 1 | 2) {
            return Err("channels must be 1 or 2".into());
        }
        match self.format {
            StreamFormat::Mp3 if !MP3_KBPS.contains(&self.bitrate) => {
                Err(format!("MP3 bitrate must be one of {MP3_KBPS:?} kbps"))
            }
            StreamFormat::Mp3 if !matches!(self.sample_rate, 44100 | 48000) => {
                Err("MP3 sample rate must be 44100 or 48000".into())
            }
            StreamFormat::Opus if !(32..=256).contains(&self.bitrate) => Err("Opus bitrate must be 32-256 kbps".into()),
            _ => Ok(()),
        }
    }

    fn stream_rate(&self) -> u32 {
        match self.format {
            StreamFormat::Mp3 => self.sample_rate,
            StreamFormat::Opus => 48000,
        }
    }

    fn mount(&self) -> String {
        let m = self.mount.trim();
        if m.starts_with('/') { m.to_string() } else { format!("/{m}") }
    }

    fn user(&self) -> &str {
        if self.user.is_empty() { "source" } else { &self.user }
    }

    /// `host:port/mount`, for messages. Never carries credentials.
    pub fn place(&self) -> String {
        format!("{}:{}{}", self.host, self.port, self.mount())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamState {
    Idle,
    Connecting,
    Live,
    Reconnecting,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StreamEvent {
    State(StreamState),
    /// Human-readable; never contains the password or a credentialed URL.
    Error(String),
    /// Once a second while live, and once at stop. `elapsed_s` counts from the
    /// current connection; `bytes_sent` and `overruns` from `start`. `buffered`: Program ring
    /// fill in samples (both channels) at that moment.
    Stats { elapsed_s: u64, bytes_sent: u64, overruns: u64, buffered: u64 },
    /// From Icecast `status-json.xsl`, every 10 s (Icecast kind only; failures are silent).
    Listeners(u32),
}

pub trait StreamEvents: Send + Sync + 'static {
    fn emit(&self, ev: StreamEvent);
}

/// Time for the reconnect backoff. Tests inject a manual one.
pub trait Sleeper: Clock {
    fn sleep(&self, d: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>>;
}

pub struct SystemSleeper;

impl Clock for SystemSleeper {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

impl Sleeper for SystemSleeper {
    fn sleep(&self, d: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(tokio::time::sleep(d))
    }
}

/// Delay before reconnect attempt `n` (0-based): 1, 2, 4, 8, 16, then 30 s.
pub fn backoff(n: usize) -> Duration {
    const S: [u64; 6] = [1, 2, 4, 8, 16, 30];
    Duration::from_secs(S[n.min(S.len() - 1)])
}

async fn stopped(rx: &mut watch::Receiver<bool>) {
    let _ = rx.wait_for(|s| *s).await;
}

/// Stream profile test: validates `cfg`, connects and completes the source handshake (same
/// method order and credentials as going live), then hangs up without sending audio.
pub async fn probe(cfg: &StreamConfig, password: &str) -> Result<String, String> {
    cfg.validate()?;
    match icecast::open(cfg, password).await {
        Ok(mut io) => {
            let _ = io.shutdown().await;
            Ok(format!("Connected to {}: the server accepted the login", cfg.place()))
        }
        Err(Fail::Retry(m) | Fail::Fatal(m)) => Err(m),
    }
}

const STABLE: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(10);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

pub struct StartError {
    pub message: String,
    /// Handed back so the caller can try again.
    pub consumer: rtrb::Consumer<f32>,
}

impl std::fmt::Debug for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

struct Run {
    stop: watch::Sender<bool>,
    thread: JoinHandle<rtrb::Consumer<f32>>,
}

pub struct Streamer {
    sleeper: Arc<dyn Sleeper>,
    title: watch::Sender<String>,
    run: Option<Run>,
}

impl Default for Streamer {
    fn default() -> Self {
        Self::new()
    }
}

impl Streamer {
    pub fn new() -> Self {
        Self::with_sleeper(Arc::new(SystemSleeper))
    }

    pub fn with_sleeper(sleeper: Arc<dyn Sleeper>) -> Self {
        Streamer { sleeper, title: watch::Sender::new(String::new()), run: None }
    }

    pub fn is_running(&self) -> bool {
        self.run.is_some()
    }

    /// Goes live. `consumer` is the Program ring (interleaved stereo f32 at `source_rate`).
    pub fn start(
        &mut self,
        cfg: StreamConfig,
        password: String,
        consumer: rtrb::Consumer<f32>,
        source_rate: u32,
        events: Arc<dyn StreamEvents>,
    ) -> Result<(), StartError> {
        let check = if self.run.is_some() { Err("already streaming".to_string()) } else { cfg.validate() };
        if let Err(message) = check {
            return Err(StartError { message, consumer });
        }
        let (stop, stop_rx) = watch::channel(false);
        let worker = Worker {
            cfg,
            password,
            source_rate,
            events,
            sleeper: self.sleeper.clone(),
            title: self.title.subscribe(),
            stop: stop_rx,
            state: StreamState::Idle,
            bytes: 0,
            overruns: 0,
        };
        let thread = std::thread::Builder::new()
            .name("stream".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("stream runtime");
                rt.block_on(worker.run(consumer))
            })
            .expect("spawn stream thread");
        self.run = Some(Run { stop, thread });
        Ok(())
    }

    /// Stops (flushing the encoder) and hands back the Program ring consumer.
    pub fn stop(&mut self) -> Option<rtrb::Consumer<f32>> {
        let run = self.run.take()?;
        run.stop.send_replace(true);
        run.thread.join().ok()
    }

    /// Now-playing title. Icecast MP3: pushed live. Harbor and Opus: used at the next connect.
    pub fn set_title(&self, title: String) {
        self.title.send_replace(title);
    }
}

impl Drop for Streamer {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Worker {
    cfg: StreamConfig,
    password: String,
    source_rate: u32,
    events: Arc<dyn StreamEvents>,
    sleeper: Arc<dyn Sleeper>,
    title: watch::Receiver<String>,
    stop: watch::Receiver<bool>,
    state: StreamState,
    bytes: u64,
    overruns: u64,
}

impl Worker {
    fn set_state(&mut self, s: StreamState) {
        if self.state != s {
            self.state = s;
            self.events.emit(StreamEvent::State(s));
        }
    }

    async fn run(mut self, mut ring: rtrb::Consumer<f32>) -> rtrb::Consumer<f32> {
        self.set_state(StreamState::Connecting);
        let mut attempt = 0;
        loop {
            let mut live_since = None;
            let msg = match self.session(&mut ring, &mut live_since).await {
                Ok(()) => break,
                Err(Fail::Fatal(m)) => {
                    self.events.emit(StreamEvent::Error(m));
                    break;
                }
                Err(Fail::Retry(m)) => m,
            };
            self.events.emit(StreamEvent::Error(msg));
            if live_since.is_some_and(|t| self.sleeper.now().duration_since(t) >= STABLE) {
                attempt = 0;
            }
            let delay = backoff(attempt);
            attempt += 1;
            self.set_state(StreamState::Reconnecting);
            tokio::select! {
                _ = stopped(&mut self.stop) => break,
                _ = self.sleeper.sleep(delay) => {}
            }
        }
        self.set_state(StreamState::Idle);
        ring
    }

    fn stats(&self, since: Instant, ring: &rtrb::Consumer<f32>) {
        let elapsed_s = self.sleeper.now().duration_since(since).as_secs();
        let buffered = ring.slots() as u64;
        self.events.emit(StreamEvent::Stats { elapsed_s, bytes_sent: self.bytes, overruns: self.overruns, buffered });
    }

    /// Moves whole stereo frames from the ring into `pcm`. A full ring means the producer is dropping.
    fn read_ring(&mut self, ring: &mut rtrb::Consumer<f32>, pcm: &mut Vec<f32>) {
        let n = ring.slots();
        if n > 0 && n == ring.buffer().capacity() {
            self.overruns += 1;
        }
        if let Ok(chunk) = ring.read_chunk(n & !1) {
            let (a, b) = chunk.as_slices();
            pcm.extend_from_slice(a);
            pcm.extend_from_slice(b);
            chunk.commit_all();
        }
    }

    /// One connection: handshake, then encode and send until stop (Ok) or failure.
    async fn session(&mut self, ring: &mut rtrb::Consumer<f32>, live_since: &mut Option<Instant>) -> Result<(), Fail> {
        let io = tokio::select! {
            _ = stopped(&mut self.stop) => return Ok(()),
            r = icecast::open(&self.cfg, &self.password) => r?,
        };
        let title = self.title.borrow_and_update().clone();
        let mut enc = encode::Encoder::new(&self.cfg, self.source_rate, &title).map_err(Fail::Fatal)?;
        // Never send stale audio queued while we were away.
        let stale = ring.slots() & !1;
        if let Ok(c) = ring.read_chunk(stale) {
            c.commit_all();
        }
        let (mut rd, mut wr) = tokio::io::split(io);
        let since = self.sleeper.now();
        *live_since = Some(since);
        self.set_state(StreamState::Live);

        let meta = icecast::Meta::new(&self.cfg, &self.password);
        let mp3 = self.cfg.format == StreamFormat::Mp3;
        let live_titles = mp3 && !self.cfg.kind.harbor();
        if mp3 {
            meta.title(title);
        }
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let mut poll = tokio::time::interval(Duration::from_secs(10));
        let (mut pcm, mut out, mut scratch) = (Vec::new(), Vec::new(), [0u8; 512]);
        loop {
            self.read_ring(ring, &mut pcm);
            enc.push(&pcm, &mut out).map_err(Fail::Fatal)?;
            pcm.clear();
            // `write` (not `write_all`) so a stop mid-send keeps track of what went out.
            let mut sent = 0;
            while sent < out.len() {
                tokio::select! {
                    _ = stopped(&mut self.stop) => break,
                    r = timeout(WRITE_TIMEOUT, wr.write(&out[sent..])) => match r {
                        Ok(Ok(n)) if n > 0 => sent += n,
                        Ok(Ok(_)) => return Err(Fail::Retry(format!("{}: server closed the connection", self.cfg.place()))),
                        Ok(Err(e)) => return Err(Fail::Retry(format!("{}: send failed: {e}", self.cfg.place()))),
                        Err(_) => return Err(Fail::Retry(format!("{}: send timed out", self.cfg.place()))),
                    },
                }
            }
            self.bytes += sent as u64;
            out.drain(..sent);
            if *self.stop.borrow() {
                break;
            }
            tokio::select! {
                _ = stopped(&mut self.stop) => break,
                r = self.title.changed() => {
                    // Always mark seen, or `changed` fires again at once.
                    let t = self.title.borrow_and_update().clone();
                    if r.is_ok() && live_titles {
                        meta.title(t);
                    }
                }
                n = rd.read(&mut scratch) => {
                    if matches!(n, Ok(0) | Err(_)) {
                        return Err(Fail::Retry(format!("{}: server closed the connection", self.cfg.place())));
                    }
                }
                _ = tick.tick() => self.stats(since, ring),
                _ = poll.tick(), if !self.cfg.kind.harbor() => meta.listeners(self.events.clone()),
                _ = tokio::time::sleep(POLL) => {}
            }
        }
        // Stopping: send what is left, the ring tail and the encoder flush, briefly.
        self.read_ring(ring, &mut pcm);
        if enc.push(&pcm, &mut out).and_then(|_| enc.finish(&mut out)).is_ok() {
            let sent = timeout(Duration::from_secs(2), async {
                wr.write_all(&out).await?;
                wr.shutdown().await
            });
            if matches!(sent.await, Ok(Ok(()))) {
                self.bytes += out.len() as u64;
            }
        }
        self.stats(since, ring);
        Ok(())
    }
}
