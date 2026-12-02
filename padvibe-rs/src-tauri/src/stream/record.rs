//! The Program mix to a file (MP3 or 16-bit WAV), live or not. One worker thread reads its own
//! Program ring (a second tap), so neither the audio callback nor the streamer ever waits on the
//! disk. A write error ends the recording and nothing else; dropping the `Recorder` finalises.

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Seek, Write};
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{unbounded, Receiver, RecvTimeoutError, Sender};

use super::{encode::Encoder, StreamConfig, StreamFormat, StreamKind};

const POLL: Duration = Duration::from_millis(20);
/// A WAV's sizes are 32-bit: a new file starts before this many bytes of samples.
const WAV_MAX_BYTES: u64 = 4_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordFormat {
    Mp3,
    Wav,
}

#[derive(Clone, Debug)]
pub struct RecordConfig {
    pub dir: PathBuf,
    pub format: RecordFormat,
    /// MP3 only, one of the LAME CBR rates (kbps).
    pub bitrate: u32,
}

/// Where the bytes go (a file; tests make one that fails).
pub trait Output: Write + Seek + Send {}
impl<T: Write + Seek + Send> Output for T {}

/// Creates a new file, failing with `AlreadyExists` rather than overwriting.
pub type Opener = Box<dyn FnMut(&Path) -> io::Result<Box<dyn Output>> + Send>;

pub fn create_new() -> Opener {
    Box::new(|path| {
        let file: File = OpenOptions::new().write(true).create_new(true).open(path)?;
        Ok(Box::new(file))
    })
}

#[derive(Clone, Debug, PartialEq)]
pub enum RecordEvent {
    /// A file was created and is being written.
    File(PathBuf),
    /// Seconds of audio written since `start`.
    Elapsed(u64),
    /// The disk was too slow: some audio is missing from the file.
    Overrun,
    /// The recording ended on an error.
    Failed(String),
    /// A file was finalised.
    Saved(PathBuf),
}

enum Cmd {
    Tap(rtrb::Consumer<f32>, u32),
    Start(RecordConfig, u64),
    Stop,
}

pub struct Recorder {
    tx: Option<Sender<Cmd>>,
    events: Receiver<(u64, RecordEvent)>,
    thread: Option<JoinHandle<()>>,
}

impl Recorder {
    pub fn new(opener: Opener) -> io::Result<Recorder> {
        let (tx, rx) = unbounded();
        let (ev_tx, events) = unbounded();
        let worker = Worker { opener, events: ev_tx, tap: None, session: None };
        let thread = thread::Builder::new().name("padvibe-record".into()).spawn(move || worker.run(rx))?;
        Ok(Recorder { tx: Some(tx), events, thread: Some(thread) })
    }

    /// A (new) Program ring. A recording in progress continues in a new file.
    pub fn tap(&self, ring: rtrb::Consumer<f32>, rate: u32) {
        self.send(Cmd::Tap(ring, rate));
    }

    /// `id` comes back with this recording's events.
    pub fn start(&self, cfg: RecordConfig, id: u64) {
        self.send(Cmd::Start(cfg, id));
    }

    /// The file is finalised on the worker thread; `Saved` follows.
    pub fn stop(&self) {
        self.send(Cmd::Stop);
    }

    pub fn events(&self) -> &Receiver<(u64, RecordEvent)> {
        &self.events
    }

    fn send(&self, cmd: Cmd) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(cmd);
        }
    }
}

impl Drop for Recorder {
    /// Blocks until the file is finalised (quitting must not leave it open).
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

enum Writer {
    Mp3(Box<Encoder>, BufWriter<Box<dyn Output>>),
    Wav(hound::WavWriter<BufWriter<Box<dyn Output>>>),
}

struct Open {
    writer: Writer,
    path: PathBuf,
    bytes: u64,
    /// Frames since the last flush.
    unflushed: u64,
}

struct Session {
    cfg: RecordConfig,
    id: u64,
    file: Option<Open>,
    seconds: f64,
    reported: u64,
}

struct Worker {
    opener: Opener,
    events: Sender<(u64, RecordEvent)>,
    tap: Option<(rtrb::Consumer<f32>, u32)>,
    session: Option<Session>,
}

/// Everything waiting in the ring, as whole frames.
fn drain(ring: &mut rtrb::Consumer<f32>, pcm: &mut Vec<f32>) {
    pcm.clear();
    if let Ok(chunk) = ring.read_chunk(ring.slots() & !1) {
        let (a, b) = chunk.as_slices();
        pcm.extend_from_slice(a);
        pcm.extend_from_slice(b);
        chunk.commit_all();
    }
}

fn open(opener: &mut Opener, cfg: &RecordConfig, rate: u32) -> Result<Open, String> {
    std::fs::create_dir_all(&cfg.dir).map_err(|e| format!("cannot create {}: {e}", cfg.dir.display()))?;
    let stamp = chrono::Local::now().format("%Y-%m-%d %H-%M-%S");
    let ext = match cfg.format {
        RecordFormat::Mp3 => "mp3",
        RecordFormat::Wav => "wav",
    };
    let mut n = 1;
    let (path, out) = loop {
        let name = if n == 1 { format!("PadVibe {stamp}.{ext}") } else { format!("PadVibe {stamp} ({n}).{ext}") };
        let path = cfg.dir.join(name);
        match opener(&path) {
            Ok(out) => break (path, BufWriter::new(out)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(e) => return Err(format!("cannot create {}: {e}", path.display())),
        }
    };
    let writer = match cfg.format {
        RecordFormat::Wav => {
            let spec = hound::WavSpec { channels: 2, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
            Writer::Wav(hound::WavWriter::new(out, spec).map_err(|e| e.to_string())?)
        }
        RecordFormat::Mp3 => {
            // Only the encoder fields matter; the rest of a stream profile is unused.
            let enc = StreamConfig {
                kind: StreamKind::Icecast,
                host: String::new(),
                port: 0,
                mount: String::new(),
                user: String::new(),
                tls: false,
                format: StreamFormat::Mp3,
                bitrate: cfg.bitrate,
                sample_rate: if rate == 44_100 { 44_100 } else { 48_000 },
                channels: 2,
                name: String::new(),
                description: String::new(),
                genre: String::new(),
                public: false,
            };
            Writer::Mp3(Box::new(Encoder::new(&enc, rate, "")?), out)
        }
    };
    Ok(Open { writer, path, bytes: 0, unflushed: 0 })
}

impl Open {
    fn write(&mut self, pcm: &[f32], rate: u32) -> Result<(), String> {
        let io = |e: io::Error| e.to_string();
        match &mut self.writer {
            Writer::Wav(w) => {
                for s in pcm {
                    w.write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).map_err(|e| e.to_string())?;
                }
                self.bytes += pcm.len() as u64 * 2;
            }
            Writer::Mp3(enc, out) => {
                let mut bytes = Vec::new();
                enc.push(pcm, &mut bytes)?;
                out.write_all(&bytes).map_err(io)?;
                self.bytes += bytes.len() as u64;
            }
        }
        // Once a second: a full disk is noticed, and a WAV's header stays valid after a crash.
        self.unflushed += pcm.len() as u64 / 2;
        if self.unflushed >= rate as u64 {
            self.unflushed = 0;
            match &mut self.writer {
                Writer::Wav(w) => w.flush().map_err(|e| e.to_string())?,
                Writer::Mp3(_, out) => out.flush().map_err(io)?,
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<PathBuf, String> {
        match self.writer {
            Writer::Wav(w) => w.finalize().map_err(|e| e.to_string())?,
            Writer::Mp3(mut enc, mut out) => {
                let mut bytes = Vec::new();
                enc.finish(&mut bytes)?;
                out.write_all(&bytes).and_then(|_| out.flush()).map_err(|e| e.to_string())?;
            }
        }
        Ok(self.path)
    }
}

impl Worker {
    fn run(mut self, rx: Receiver<Cmd>) {
        let mut pcm = Vec::new();
        loop {
            let cmd = match &self.session {
                Some(_) => rx.recv_timeout(POLL),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match cmd {
                Ok(Cmd::Start(cfg, id)) => {
                    self.end(&mut pcm);
                    self.discard(&mut pcm); // what the ring held before Record was pressed
                    self.session = Some(Session { cfg, id, file: None, seconds: 0.0, reported: 0 });
                }
                Ok(Cmd::Tap(ring, rate)) => {
                    self.pump(&mut pcm);
                    self.close_file();
                    self.tap = Some((ring, rate));
                    self.discard(&mut pcm);
                }
                Ok(Cmd::Stop) => self.end(&mut pcm),
                Err(RecvTimeoutError::Timeout) => self.pump(&mut pcm),
                Err(RecvTimeoutError::Disconnected) => return self.end(&mut pcm),
            }
        }
    }

    fn discard(&mut self, pcm: &mut Vec<f32>) {
        if let Some((ring, _)) = &mut self.tap {
            drain(ring, pcm);
        }
    }

    fn emit(&self, ev: RecordEvent) {
        if let Some(s) = &self.session {
            let _ = self.events.send((s.id, ev));
        }
    }

    /// Writes what the ring holds; an error ends the recording.
    fn pump(&mut self, pcm: &mut Vec<f32>) {
        if let Err(why) = self.try_pump(pcm) {
            // Whatever reached the disk stays; finalising may fail too.
            if let Some(file) = self.session.as_mut().and_then(|s| s.file.take()) {
                let _ = file.finish();
            }
            self.emit(RecordEvent::Failed(why));
            self.session = None;
        }
    }

    fn try_pump(&mut self, pcm: &mut Vec<f32>) -> Result<(), String> {
        let (Some(session), Some((ring, rate))) = (&mut self.session, &mut self.tap) else { return Ok(()) };
        let full = ring.slots() == ring.buffer().capacity();
        drain(ring, pcm);
        let mut events = Vec::new();
        if session.file.is_none() {
            let file = open(&mut self.opener, &session.cfg, *rate)?;
            events.push(RecordEvent::File(file.path.clone()));
            session.file = Some(file);
        } else if full {
            events.push(RecordEvent::Overrun);
        }
        let mut rotate = false;
        if let Some(file) = &mut session.file {
            file.write(pcm, *rate)?;
            rotate = session.cfg.format == RecordFormat::Wav && file.bytes >= WAV_MAX_BYTES;
        }
        session.seconds += pcm.len() as f64 / 2.0 / *rate as f64;
        if session.seconds as u64 != session.reported {
            session.reported = session.seconds as u64;
            events.push(RecordEvent::Elapsed(session.reported));
        }
        for e in events {
            self.emit(e);
        }
        if rotate {
            self.close_file();
        }
        Ok(())
    }

    fn close_file(&mut self) {
        let Some(file) = self.session.as_mut().and_then(|s| s.file.take()) else { return };
        match file.finish() {
            Ok(path) => self.emit(RecordEvent::Saved(path)),
            Err(why) => {
                self.emit(RecordEvent::Failed(why));
                self.session = None;
            }
        }
    }

    fn end(&mut self, pcm: &mut Vec<f32>) {
        self.pump(pcm);
        self.close_file();
        self.session = None;
    }
}
