//! Streamer against an in-process fake Icecast / harbor server. No real network.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use padvibe_lib::clock::{Clock, ManualClock};
use padvibe_lib::stream::{
    Sleeper, StreamConfig, StreamEvent, StreamEvents, StreamFormat, StreamKind, StreamState, Streamer,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

const PASSWORD: &str = "s3cr3t-pw";

// ---------------------------------------------------------------- fake server

#[derive(Clone, Debug)]
struct Req {
    line: String,
    headers: Vec<(String, String)>,
}

impl Req {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    fn method(&self) -> &str {
        self.line.split(' ').next().unwrap_or("")
    }
}

#[derive(Default)]
struct Server {
    reqs: Mutex<Vec<Req>>,
    /// Bytes received on source connections, one entry per connection.
    bodies: Mutex<Vec<Vec<u8>>>,
    /// Methods answered with 405 (to force the fallback).
    reject: Mutex<Vec<&'static str>>,
    /// Upcoming source connections to close right after the handshake.
    auto_drop: AtomicUsize,
    kill: Notify,
    sources: AtomicUsize,
    /// Source connections whose read loop has ended.
    done: AtomicUsize,
}

impl Server {
    async fn start() -> (Arc<Server>, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = Arc::new(Server::default());
        let s = srv.clone();
        tokio::spawn(async move {
            loop {
                let (sock, _) = listener.accept().await.unwrap();
                tokio::spawn(s.clone().handle(sock));
            }
        });
        (srv, port)
    }

    fn reqs(&self) -> Vec<Req> {
        self.reqs.lock().unwrap().clone()
    }

    fn source_reqs(&self) -> Vec<Req> {
        self.reqs().into_iter().filter(|r| matches!(r.method(), "PUT" | "SOURCE")).collect()
    }

    async fn handle(self: Arc<Self>, mut sock: TcpStream) {
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if sock.read(&mut b).await.unwrap_or(0) == 0 {
                return;
            }
            head.push(b[0]);
        }
        let text = String::from_utf8(head).unwrap();
        let mut lines = text.split("\r\n");
        let line = lines.next().unwrap().to_string();
        let headers = lines
            .filter(|l| !l.is_empty())
            .map(|l| {
                let (k, v) = l.split_once(':').unwrap();
                (k.trim().to_string(), v.trim().to_string())
            })
            .collect();
        let req = Req { line, headers };
        self.reqs.lock().unwrap().push(req.clone());

        let want = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("source:{PASSWORD}"))
        );
        let public = req.line.contains("/status-json.xsl");
        if !public && req.header("authorization") != Some(want.as_str()) {
            let _ = sock.write_all(b"HTTP/1.0 401 Unauthorized\r\n\r\n").await;
            return;
        }
        match req.method() {
            "GET" if req.line.contains("/status-json.xsl") => {
                let body = r#"{"icestats":{"source":{"listenurl":"http://x:8000/main","listeners":7}}}"#;
                let _ = sock
                    .write_all(format!("HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes())
                    .await;
            }
            "GET" => {
                let _ = sock.write_all(b"HTTP/1.0 200 OK\r\nContent-Length: 0\r\n\r\n").await;
            }
            m if self.reject.lock().unwrap().contains(&m) => {
                let _ = sock.write_all(b"HTTP/1.0 405 Method Not Allowed\r\n\r\n").await;
            }
            m => {
                let reply: &[u8] =
                    if m == "PUT" { b"HTTP/1.1 100 Continue\r\n\r\n" } else { b"HTTP/1.0 200 OK\r\n\r\n" };
                sock.write_all(reply).await.unwrap();
                let idx = {
                    let mut bodies = self.bodies.lock().unwrap();
                    bodies.push(Vec::new());
                    bodies.len() - 1
                };
                self.sources.fetch_add(1, Ordering::SeqCst);
                let drop_now = self
                    .auto_drop
                    .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                    .is_ok();
                if drop_now {
                    return;
                }
                let mut buf = vec![0u8; 16384];
                loop {
                    tokio::select! {
                        n = sock.read(&mut buf) => match n {
                            Ok(0) | Err(_) => break,
                            Ok(n) => self.bodies.lock().unwrap()[idx].extend_from_slice(&buf[..n]),
                        },
                        _ = self.kill.notified() => break,
                    }
                }
                self.done.fetch_add(1, Ordering::SeqCst);
            }
        }
    }
}

// ---------------------------------------------------------------- helpers

#[derive(Default)]
struct Events(Mutex<Vec<StreamEvent>>);

impl StreamEvents for Events {
    fn emit(&self, ev: StreamEvent) {
        self.0.lock().unwrap().push(ev);
    }
}

impl Events {
    fn all(&self) -> Vec<StreamEvent> {
        self.0.lock().unwrap().clone()
    }
    fn states(&self) -> Vec<StreamState> {
        self.all().into_iter().filter_map(|e| if let StreamEvent::State(s) = e { Some(s) } else { None }).collect()
    }
    fn count(&self, s: StreamState) -> usize {
        self.states().into_iter().filter(|x| *x == s).count()
    }
}

/// Sleeps return at once and move the manual clock; requested delays are recorded.
#[derive(Default)]
struct FakeTimer {
    clock: ManualClock,
    sleeps: Mutex<Vec<Duration>>,
}

impl Clock for FakeTimer {
    fn now(&self) -> Instant {
        self.clock.now()
    }
}

impl Sleeper for FakeTimer {
    fn sleep(&self, d: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        self.sleeps.lock().unwrap().push(d);
        self.clock.advance(d);
        Box::pin(async {})
    }
}

fn cfg(kind: StreamKind, port: u16) -> StreamConfig {
    StreamConfig {
        kind,
        host: "127.0.0.1".into(),
        port,
        mount: "/main".into(),
        user: "source".into(),
        tls: false,
        format: StreamFormat::Mp3,
        bitrate: 128,
        sample_rate: 44100,
        channels: 2,
        name: "Peace Radio".into(),
        description: "Live".into(),
        genre: "Talk".into(),
        public: false,
    }
}

async fn wait(what: &str, mut f: impl FnMut() -> bool) {
    for _ in 0..1000 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

fn ring(secs: usize) -> (rtrb::Producer<f32>, rtrb::Consumer<f32>) {
    rtrb::RingBuffer::new(48000 * 2 * secs)
}

fn sine(frames: usize) -> Vec<f32> {
    (0..frames)
        .flat_map(|i| {
            let v = (i as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 0.5;
            [v, v]
        })
        .collect()
}

fn no_secret_leaks(ev: &Events) {
    for e in ev.all() {
        let text = format!("{e:?}");
        assert!(!text.contains(PASSWORD), "event leaks password: {text}");
    }
}

// ---------------------------------------------------------------- tests

#[tokio::test(flavor = "multi_thread")]
async fn icecast_put_with_headers_and_basic_auth() {
    let (srv, port) = Server::start().await;
    let ev = Arc::new(Events::default());
    let mut s = Streamer::new();
    let (_p, c) = ring(2);
    s.start(cfg(StreamKind::Icecast, port), PASSWORD.into(), c, 48000, ev.clone()).unwrap();
    wait("live", || ev.states().contains(&StreamState::Live)).await;
    assert!(s.stop().is_some(), "consumer handed back");

    let r = &srv.source_reqs()[0];
    assert_eq!(r.line, "PUT /main HTTP/1.1");
    assert_eq!(r.header("expect"), Some("100-continue"));
    assert_eq!(r.header("content-type"), Some("audio/mpeg"));
    assert_eq!(r.header("ice-name"), Some("Peace Radio"));
    assert_eq!(r.header("ice-description"), Some("Live"));
    assert_eq!(r.header("ice-genre"), Some("Talk"));
    assert_eq!(r.header("ice-public"), Some("0"));
    assert_eq!(r.header("host"), Some(format!("127.0.0.1:{port}").as_str()));
    assert_eq!(ev.states(), vec![StreamState::Connecting, StreamState::Live, StreamState::Idle]);
}

#[tokio::test(flavor = "multi_thread")]
async fn harbor_uses_legacy_source_first_without_expect() {
    let (srv, port) = Server::start().await;
    let ev = Arc::new(Events::default());
    let mut s = Streamer::new();
    let (_p, c) = ring(2);
    s.start(cfg(StreamKind::LibretimeMain, port), PASSWORD.into(), c, 48000, ev.clone()).unwrap();
    wait("live", || ev.states().contains(&StreamState::Live)).await;
    s.stop();
    let r = &srv.source_reqs()[0];
    assert_eq!(r.line, "SOURCE /main HTTP/1.0");
    assert_eq!(r.header("expect"), None);
    assert_eq!(srv.source_reqs().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn harbor_falls_back_from_source_to_put() {
    let (srv, port) = Server::start().await;
    srv.reject.lock().unwrap().push("SOURCE");
    let ev = Arc::new(Events::default());
    let mut s = Streamer::new();
    let (_p, c) = ring(2);
    s.start(cfg(StreamKind::LibretimeShow, port), PASSWORD.into(), c, 48000, ev.clone()).unwrap();
    wait("live", || ev.states().contains(&StreamState::Live)).await;
    s.stop();
    let methods: Vec<String> = srv.source_reqs().iter().map(|r| r.method().to_string()).collect();
    assert_eq!(methods, vec!["SOURCE", "PUT"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn icecast_falls_back_from_put_to_source() {
    let (srv, port) = Server::start().await;
    srv.reject.lock().unwrap().push("PUT");
    let ev = Arc::new(Events::default());
    let mut s = Streamer::new();
    let (_p, c) = ring(2);
    s.start(cfg(StreamKind::Icecast, port), PASSWORD.into(), c, 48000, ev.clone()).unwrap();
    wait("live", || ev.states().contains(&StreamState::Live)).await;
    s.stop();
    let methods: Vec<String> = srv.source_reqs().iter().map(|r| r.method().to_string()).collect();
    assert_eq!(methods, vec!["PUT", "SOURCE"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_password_is_an_error_without_retries() {
    let (srv, port) = Server::start().await;
    let ev = Arc::new(Events::default());
    let timer = Arc::new(FakeTimer::default());
    let mut s = Streamer::with_sleeper(timer.clone());
    let (_p, c) = ring(2);
    s.start(cfg(StreamKind::Icecast, port), "wrong-pw".into(), c, 48000, ev.clone()).unwrap();
    wait("idle", || ev.states().last() == Some(&StreamState::Idle)).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    s.stop();
    assert_eq!(ev.states(), vec![StreamState::Connecting, StreamState::Idle]);
    let err = ev.all().into_iter().find_map(|e| if let StreamEvent::Error(t) = e { Some(t) } else { None });
    assert!(err.unwrap().contains("401"));
    assert!(timer.sleeps.lock().unwrap().is_empty(), "no backoff after 401");
    assert_eq!(srv.reqs().len(), 1, "no fallback or retry after 401");
    for e in ev.all() {
        assert!(!format!("{e:?}").contains("wrong-pw"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn metadata_is_utf8_url_encoded_with_auth() {
    let (srv, port) = Server::start().await;
    let ev = Arc::new(Events::default());
    let mut s = Streamer::new();
    let (_p, c) = ring(2);
    s.start(cfg(StreamKind::Icecast, port), PASSWORD.into(), c, 48000, ev.clone()).unwrap();
    wait("live", || ev.states().contains(&StreamState::Live)).await;
    let title = "മലയാളം / हिन्दी & العربية ?=#";
    s.set_title(title.into());
    let is_meta = |r: &Req| r.line.contains("/admin/metadata") && r.line.contains("song=%");
    wait("metadata", || srv.reqs().iter().any(is_meta)).await;
    s.stop();
    let r = srv.reqs().into_iter().find(is_meta).unwrap();
    let path = r.line.split(' ').nth(1).unwrap();
    assert!(path.starts_with("/admin/metadata?mode=updinfo&mount=%2Fmain&song="), "{path}");
    let song = path.split("song=").nth(1).unwrap();
    assert_eq!(percent_encoding::percent_decode_str(song).decode_utf8().unwrap(), title);
    assert!(!path.contains(PASSWORD));
}

#[tokio::test(flavor = "multi_thread")]
async fn harbor_mp3_title_only_at_connect() {
    let (srv, port) = Server::start().await;
    let ev = Arc::new(Events::default());
    let mut s = Streamer::new();
    s.set_title("First".into());
    let (_p, c) = ring(2);
    s.start(cfg(StreamKind::LibretimeMain, port), PASSWORD.into(), c, 48000, ev.clone()).unwrap();
    wait("connect metadata", || srv.reqs().iter().any(|r| r.line.contains("song=First"))).await;
    s.set_title("Second".into());
    tokio::time::sleep(Duration::from_millis(300)).await;
    s.stop();
    assert!(!srv.reqs().iter().any(|r| r.line.contains("song=Second")));
}

#[tokio::test(flavor = "multi_thread")]
async fn listeners_polled_from_status_json() {
    let (_srv, port) = Server::start().await;
    let ev = Arc::new(Events::default());
    let mut s = Streamer::new();
    let (_p, c) = ring(2);
    s.start(cfg(StreamKind::Icecast, port), PASSWORD.into(), c, 48000, ev.clone()).unwrap();
    wait("listeners", || ev.all().contains(&StreamEvent::Listeners(7))).await;
    s.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn disconnect_reconnects_with_backoff_and_resets_after_stable() {
    let (srv, port) = Server::start().await;
    srv.auto_drop.store(3, Ordering::SeqCst);
    let ev = Arc::new(Events::default());
    let timer = Arc::new(FakeTimer::default());
    let mut s = Streamer::with_sleeper(timer.clone());
    let (_p, c) = ring(2);
    s.start(cfg(StreamKind::Icecast, port), PASSWORD.into(), c, 48000, ev.clone()).unwrap();
    wait("4th connection", || srv.sources.load(Ordering::SeqCst) == 4 && ev.count(StreamState::Live) == 4).await;
    let secs = |v: &[Duration]| v.iter().map(|d| d.as_secs()).collect::<Vec<_>>();
    assert_eq!(secs(&timer.sleeps.lock().unwrap()), vec![1, 2, 4]);

    // 30 s of stable streaming resets the backoff.
    timer.clock.advance(Duration::from_secs(31));
    srv.kill.notify_waiters();
    wait("5th connection", || ev.count(StreamState::Live) == 5).await;
    assert_eq!(secs(&timer.sleeps.lock().unwrap()), vec![1, 2, 4, 1]);
    s.stop();
    assert_eq!(ev.count(StreamState::Reconnecting), 4);
    assert_eq!(ev.states().last(), Some(&StreamState::Idle));
    no_secret_leaks(&ev);
}

#[test]
fn backoff_schedule_caps_at_30s() {
    let d: Vec<u64> = (0..8).map(|n| padvibe_lib::stream::backoff(n).as_secs()).collect();
    assert_eq!(d, vec![1, 2, 4, 8, 16, 30, 30, 30]);
}

#[tokio::test(flavor = "multi_thread")]
async fn received_mp3_decodes_to_input_length() {
    let (srv, port) = Server::start().await;
    let ev = Arc::new(Events::default());
    let mut s = Streamer::new();
    let (mut p, c) = ring(4);
    // Program at 48 kHz, stream at 44.1 kHz: exercises the resampler.
    s.start(cfg(StreamKind::Icecast, port), PASSWORD.into(), c, 48000, ev.clone()).unwrap();
    wait("live", || ev.states().contains(&StreamState::Live)).await;
    let input = 48000 * 2;
    for v in sine(input) {
        p.push(v).unwrap();
    }
    wait("ring drained", || p.slots() == p.buffer().capacity()).await;
    s.stop();
    wait("server read all", || srv.done.load(Ordering::SeqCst) == 1).await;
    let body = srv.bodies.lock().unwrap()[0].clone();
    let sent = ev.all().into_iter().filter_map(|e| if let StreamEvent::Stats { bytes_sent, .. } = e { Some(bytes_sent) } else { None }).last();
    assert!(sent.unwrap_or(0) <= body.len() as u64);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("got.mp3");
    std::fs::write(&path, &body).unwrap();
    let d = padvibe_lib::audio::decode::decode_file(&path).unwrap();
    assert_eq!(d.sample_rate, 44100);
    assert_eq!(d.channels, 2);
    let expect = input * 44100 / 48000;
    // LAME adds its encoder delay (576 + 529) and pads the last frame (< 1152).
    assert!(d.frames >= expect && d.frames <= expect + 1105 + 1152, "decoded {} want ~{expect}", d.frames);
    let peak = d.samples.iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!(peak > 0.3 && peak < 0.7, "peak {peak}");
}

#[tokio::test(flavor = "multi_thread")]
async fn opus_stream_is_ogg_with_title_tag_and_granule_matching_input() {
    let (srv, port) = Server::start().await;
    let ev = Arc::new(Events::default());
    let mut s = Streamer::new();
    s.set_title("നമസ്കാരം".into());
    let (mut p, c) = ring(4);
    let mut conf = cfg(StreamKind::Icecast, port);
    conf.format = StreamFormat::Opus;
    conf.sample_rate = 48000;
    conf.bitrate = 96;
    s.start(conf, PASSWORD.into(), c, 48000, ev.clone()).unwrap();
    wait("live", || ev.states().contains(&StreamState::Live)).await;
    let input = 48000;
    for v in sine(input) {
        p.push(v).unwrap();
    }
    wait("ring drained", || p.slots() == p.buffer().capacity()).await;
    s.stop();
    wait("server read all", || srv.done.load(Ordering::SeqCst) == 1).await;
    assert_eq!(srv.source_reqs()[0].header("content-type"), Some("application/ogg"));
    assert!(!srv.reqs().iter().any(|r| r.line.contains("/admin/metadata")), "opus: no updinfo");

    let body = srv.bodies.lock().unwrap()[0].clone();
    let mut rd = ogg::PacketReader::new(std::io::Cursor::new(body));
    let head = rd.read_packet_expected().unwrap();
    assert!(head.data.starts_with(b"OpusHead"));
    assert_eq!(head.data[9], 2);
    let pre_skip = u16::from_le_bytes([head.data[10], head.data[11]]) as u64;
    let tags = rd.read_packet_expected().unwrap();
    assert!(tags.data.starts_with(b"OpusTags"));
    assert!(tags.data.windows(b"TITLE=".len()).any(|w| w == b"TITLE="));
    assert!(String::from_utf8_lossy(&tags.data).contains("TITLE=നമസ്കാരം"));
    let mut last = None;
    while let Some(pk) = rd.read_packet().unwrap() {
        last = Some(pk);
    }
    let last = last.unwrap();
    assert!(last.last_in_stream());
    assert_eq!(last.absgp_page() - pre_skip, input as u64);
}

#[test]
fn config_validation() {
    let mut c = cfg(StreamKind::Icecast, 8000);
    assert!(c.validate().is_ok());
    c.bitrate = 100;
    assert!(c.validate().is_err(), "mp3 needs a LAME bitrate");
    c.bitrate = 320;
    c.sample_rate = 32000;
    assert!(c.validate().is_err());
    c.sample_rate = 48000;
    c.format = StreamFormat::Opus;
    c.bitrate = 320;
    assert!(c.validate().is_err(), "opus 32-256");
    c.bitrate = 32;
    c.channels = 3;
    assert!(c.validate().is_err());
}
