//! Broadcast in the controller: profiles and keychain secrets, inputs, Program settings, pad
//! sends, and going live end to end (null audio device -> Program tap -> streamer -> a fake
//! Icecast server on 127.0.0.1).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use padvibe_lib::audio::engine::{Engine, EngineHandle, EngineSettings};
use padvibe_lib::audio::sink::{NullSinkFactory, SinkFactory};
use padvibe_lib::clock::{Clock, SystemClock};
use padvibe_lib::controller::{Controller, CtlError, InputArg, MemorySecrets, SecretStore};
use padvibe_lib::model::{Pad, PadGroup};
use padvibe_lib::snapshot::{Emitter, RecordingEmitter};
use padvibe_lib::storage::broadcast::{ProfileFormat, ProfileKind, StreamProfile};
use padvibe_lib::storage::Storage;

const DEV: &str = "Null Output";
const OTHER: &str = "Other Output";
const MIC: &str = "Mic";
const PASSWORD: &str = "s3cr3t-pw";
const RATE: u32 = 48000;
const TIMEOUT: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------- fake Icecast (std threads)

#[derive(Default)]
struct Server {
    /// Request lines (`PUT /live HTTP/1.1`, `GET /admin/metadata?...`).
    lines: Mutex<Vec<String>>,
    /// Bytes of each source connection.
    bodies: Mutex<Vec<Vec<u8>>>,
    sources: AtomicUsize,
    done: AtomicUsize,
}

impl Server {
    fn start() -> (Arc<Server>, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = Arc::new(Server::default());
        let s = srv.clone();
        std::thread::spawn(move || {
            for sock in listener.incoming().flatten() {
                let s = s.clone();
                std::thread::spawn(move || s.handle(sock));
            }
        });
        (srv, port)
    }

    fn handle(&self, mut sock: TcpStream) {
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if sock.read(&mut b).unwrap_or(0) == 0 {
                return;
            }
            head.push(b[0]);
        }
        let text = String::from_utf8_lossy(&head).into_owned();
        let line = text.lines().next().unwrap_or_default().to_string();
        self.lines.lock().unwrap().push(line.clone());
        let auth = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("source:{PASSWORD}")));
        if !text.lines().any(|l| l.eq_ignore_ascii_case(&format!("authorization: {auth}"))) {
            let _ = sock.write_all(b"HTTP/1.0 401 Unauthorized\r\n\r\n");
            return;
        }
        if line.starts_with("GET") {
            let _ = sock.write_all(b"HTTP/1.0 200 OK\r\nContent-Length: 0\r\n\r\n");
            return;
        }
        let reply: &[u8] = if line.starts_with("PUT") { b"HTTP/1.1 100 Continue\r\n\r\n" } else { b"HTTP/1.0 200 OK\r\n\r\n" };
        sock.write_all(reply).unwrap();
        let idx = {
            let mut bodies = self.bodies.lock().unwrap();
            bodies.push(Vec::new());
            bodies.len() - 1
        };
        self.sources.fetch_add(1, Ordering::SeqCst);
        let mut buf = [0u8; 16384];
        loop {
            match sock.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => self.bodies.lock().unwrap()[idx].extend_from_slice(&buf[..n]),
            }
        }
        self.done.fetch_add(1, Ordering::SeqCst);
    }

    fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().clone()
    }
}

// ---------------------------------------------------------------- rig

struct Rig {
    sink: Arc<NullSinkFactory>,
    ctl: Controller,
    em: Arc<RecordingEmitter>,
    secrets: Arc<MemorySecrets>,
    dir: tempfile::TempDir,
    pumping: Arc<AtomicBool>,
}

fn write_sine(path: &Path, seconds: f32) {
    let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for n in 0..(seconds * RATE as f32) as usize {
        w.write_sample(0.5 * (n as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin()).unwrap();
    }
    w.finalize().unwrap();
}

fn engine(sink: &Arc<NullSinkFactory>) -> EngineHandle {
    Engine::start(sink.clone() as Arc<dyn SinkFactory>, EngineSettings::default()).unwrap()
}

fn open_ctl(dir: &Path, sink: &Arc<NullSinkFactory>, em: &Arc<RecordingEmitter>, secrets: &Arc<MemorySecrets>) -> Controller {
    let (storage, _) = Storage::open(&dir.join("db")).unwrap();
    let e = engine(sink);
    let mut ctl =
        Controller::new(storage, e.clone(), e.events(), em.clone() as Arc<dyn Emitter>, Arc::new(SystemClock) as Arc<dyn Clock>)
            .unwrap();
    ctl.set_secret_store(secrets.clone() as Arc<dyn SecretStore>);
    ctl
}

/// Pad 0 "Morning Show" plays a 3 s 440 Hz sine. Two output devices, one 2-channel input.
fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let tone = dir.path().join("tone.wav");
    write_sine(&tone, 3.0);
    {
        let (storage, _) = Storage::open(&dir.path().join("db")).unwrap();
        let mut pads: Vec<Pad> = (1..=4).map(Pad::empty).collect();
        pads[0].name = "Morning Show".into();
        pads[0].send_program = true; // pads are off air by default; this one goes to air
        pads[0].path = Some(tone.to_string_lossy().into_owned());
        storage.save_group(&PadGroup { id: "default".into(), name: "Default".into(), pads }, 0).unwrap();
    }
    let sink = Arc::new(NullSinkFactory::new(&[(DEV, RATE, 2), (OTHER, RATE, 2)]).with_inputs(&[(MIC, RATE, 2)]));
    let em = Arc::new(RecordingEmitter::default());
    let secrets = Arc::new(MemorySecrets::default());
    let ctl = open_ctl(dir.path(), &sink, &em, &secrets);
    // The devices' audio callbacks, in real time (10 ms blocks).
    let pumping = Arc::new(AtomicBool::new(true));
    {
        let (sink, pumping) = (sink.clone(), pumping.clone());
        std::thread::spawn(move || {
            while pumping.load(Ordering::Relaxed) {
                sink.pump(DEV, 480);
                sink.pump(OTHER, 480);
                std::thread::sleep(Duration::from_millis(10));
            }
        });
    }
    Rig { sink, ctl, em, secrets, dir, pumping }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.pumping.store(false, Ordering::Relaxed);
    }
}

impl Rig {
    fn until(&mut self, what: &str, cond: impl Fn(&Rig) -> bool) {
        let end = Instant::now() + TIMEOUT;
        loop {
            self.ctl.tick();
            if cond(self) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for {what}: {:?}", self.ctl.broadcast_view());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn state(&self) -> &'static str {
        self.ctl.broadcast_view().state
    }

    fn reopen(&mut self) {
        let dir = self.dir.path().to_path_buf();
        self.ctl = open_ctl(&dir, &self.sink, &self.em, &self.secrets);
    }
}

fn profile(port: u16) -> StreamProfile {
    StreamProfile {
        id: None,
        name: "Station".into(),
        kind: ProfileKind::Icecast,
        host: "127.0.0.1".into(),
        port,
        mount: "/live".into(),
        user: String::new(),
        tls: false,
        format: ProfileFormat::Mp3,
        bitrate: 128,
        sample_rate: 44100,
        channels: 2,
        name_tag: "PadVibe".into(),
        description: String::new(),
        genre: String::new(),
        public: false,
    }
}

fn input(id: Option<i64>) -> InputArg {
    InputArg {
        id,
        device_name: MIC.into(),
        channels: (0, Some(1)),
        name: String::new(),
        mute: false,
        to_program: true,
        monitor: false,
        talkover: true,
    }
}

/// Every snapshot and event the controller produced, as JSON.
fn everything_sent(r: &Rig) -> String {
    let states = serde_json::to_string(&*r.em.states.lock().unwrap()).unwrap();
    let bc = serde_json::to_string(&*r.em.broadcasts.lock().unwrap()).unwrap();
    let notices = r.em.notices.lock().unwrap().join("\n");
    format!("{states}{bc}{notices}{}", serde_json::to_string(&r.ctl.state_snapshot()).unwrap())
}

// ---------------------------------------------------------------- tests

#[test]
fn profiles_keep_the_password_in_the_secret_store_only() {
    let mut r = rig();
    let id = r.ctl.stream_profile_save(profile(8000), None).unwrap();
    let v = r.ctl.broadcast_view();
    assert_eq!((v.profiles.len(), v.profiles[0].has_password, v.profiles[0].profile.id), (1, false, Some(id)));
    assert_eq!(
        r.ctl.stream_go_live(id),
        Err(CtlError::Broadcast("No password saved for this profile. Enter it and save the profile".into()))
    );

    r.ctl.stream_profile_save(StreamProfile { id: Some(id), ..profile(8000) }, Some(PASSWORD.into())).unwrap();
    assert!(r.ctl.broadcast_view().profiles[0].has_password);
    assert_eq!(r.secrets.0.lock().unwrap().values().cloned().collect::<Vec<_>>(), vec![PASSWORD.to_string()]);
    // None keeps it; the stored one is what a test connection uses.
    r.ctl.stream_profile_save(StreamProfile { id: Some(id), name: "Renamed".into(), ..profile(8000) }, None).unwrap();
    let (_, pw) = r.ctl.stream_profile_target(&StreamProfile { id: Some(id), ..profile(8000) }, None).unwrap();
    assert_eq!(pw, PASSWORD);
    assert_eq!(
        r.ctl.stream_profile_target(&profile(8000), None).unwrap_err().to_string(),
        "Enter the password first"
    );

    // Bad config and names are refused before anything is stored.
    let bad = StreamProfile { bitrate: 100, ..profile(8000) };
    assert!(r.ctl.stream_profile_save(bad, None).unwrap_err().to_string().contains("MP3 bitrate"));
    assert_eq!(r.ctl.stream_profile_save(StreamProfile { name: " ".into(), ..profile(8000) }, None), Err(CtlError::EmptyName));
    assert_eq!(r.ctl.stream_profile_save(StreamProfile { id: Some(99), ..profile(8000) }, None), Err(CtlError::InvalidIndex));

    // Survives a restart; the password is in no snapshot, event or database byte.
    r.ctl.tick();
    r.reopen();
    let v = r.ctl.broadcast_view();
    assert_eq!((v.profiles[0].profile.name.as_str(), v.profiles[0].has_password), ("Renamed", true));
    assert!(!everything_sent(&r).contains(PASSWORD));
    let db = std::fs::read(r.dir.path().join("db").join("padvibe.db")).unwrap();
    assert!(!db.windows(PASSWORD.len()).any(|w| w == PASSWORD.as_bytes()), "password in the database file");

    // "" removes the password; delete removes the profile (and any secret).
    r.ctl.stream_profile_save(StreamProfile { id: Some(id), ..profile(8000) }, Some(String::new())).unwrap();
    assert!(!r.ctl.broadcast_view().profiles[0].has_password);
    assert!(r.secrets.0.lock().unwrap().is_empty());
    r.ctl.stream_profile_save(StreamProfile { id: Some(id), ..profile(8000) }, Some(PASSWORD.into())).unwrap();
    r.ctl.stream_profile_delete(id).unwrap();
    assert!(r.ctl.broadcast_view().profiles.is_empty());
    assert!(r.secrets.0.lock().unwrap().is_empty());
    assert_eq!(r.ctl.stream_profile_delete(id), Err(CtlError::InvalidIndex));
}

struct NoKeychain;

impl SecretStore for NoKeychain {
    fn get(&self, _: &str) -> Result<Option<String>, String> {
        Err("The OS keychain is not available: no secure storage".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        Err("The OS keychain is not available: no secure storage".into())
    }
    fn delete(&self, _: &str) -> Result<(), String> {
        Err("The OS keychain is not available: no secure storage".into())
    }
}

#[test]
fn an_unavailable_keychain_is_a_clear_error_and_nothing_is_saved() {
    let mut r = rig();
    r.ctl.set_secret_store(Arc::new(NoKeychain));
    let e = r.ctl.stream_profile_save(profile(8000), Some(PASSWORD.into())).unwrap_err().to_string();
    assert!(e.contains("keychain is not available"), "{e}");
    assert!(!e.contains(PASSWORD));
    assert!(r.ctl.broadcast_view().profiles.is_empty());
}

#[test]
fn inputs_program_settings_and_pad_sends_apply_and_persist() {
    let mut r = rig();
    r.until("input devices", |r| r.ctl.list_input_devices().iter().any(|d| d.name == MIC && d.channels == 2));

    let id = r.ctl.set_input(input(None)).unwrap();
    r.until("the capture stream", |r| r.sink.inputs_open(MIC) == 1);
    r.until("the input to report a signal", |r| r.ctl.broadcast_view().inputs[0].status == "ok");
    let v = r.ctl.broadcast_view().inputs[0].clone();
    assert_eq!((v.id, v.name.as_str(), v.channels, v.volume, v.talkover), (id, MIC, (0, Some(1)), 1.0, true));
    r.ctl.set_input_volume(id, 0.5).unwrap();
    r.ctl.set_input(InputArg { name: "Host mic".into(), mute: true, ..input(Some(id)) }).unwrap();
    let v = r.ctl.broadcast_view().inputs[0].clone();
    assert_eq!((v.name.as_str(), v.mute, v.volume), ("Host mic", true, 0.5), "set_input keeps the volume");
    assert_eq!(r.ctl.set_input(InputArg { channels: (1, Some(1)), ..input(None) }), Err(CtlError::InvalidValue));
    assert_eq!(r.ctl.set_input(input(Some(77))), Err(CtlError::InvalidIndex));
    assert_eq!(r.ctl.set_input_volume(id, f64::NAN), Err(CtlError::InvalidValue));

    r.ctl.set_program_volume(0.5).unwrap();
    for (k, v, ok) in [
        ("duckDb", "-20", true),
        ("duckDb", "x", false),
        ("autoConnect", "yes", false),
        ("cueDevice", OTHER, true),
        ("cueChannels", "2,3", true),
        ("cueChannels", "2", false),
    ] {
        assert_eq!(r.ctl.set_setting(k, v).is_ok(), ok, "{k}={v}");
    }
    r.ctl.set_setting("programVolume", "0.25").unwrap();

    // The send is per pad and persisted (new pads default to off air, see storage_broadcast).
    let pad = &r.ctl.state_snapshot().banks[0].pads[0];
    assert_eq!((pad.send_program, pad.program_volume), (true, 1.0));
    r.ctl.set_pad_program(0, false, 0.3).unwrap();
    assert_eq!(r.ctl.set_pad_program(99, true, 1.0), Err(CtlError::InvalidIndex));

    r.reopen();
    let v = r.ctl.broadcast_view();
    assert_eq!((v.program_volume, v.duck_db, v.cue_device.as_deref(), v.cue_channels), (0.25, -20.0, Some(OTHER), Some([2, 3])));
    assert_eq!((v.inputs[0].name.as_str(), v.inputs[0].volume, v.inputs[0].mute), ("Host mic", 0.5, true));
    let pad = &r.ctl.state_snapshot().banks[0].pads[0];
    assert_eq!((pad.send_program, pad.program_volume), (false, 0.3));
    r.ctl.set_setting("duckDb", "-40").unwrap();
    assert_eq!(r.ctl.broadcast_view().duck_db, -30.0, "clamped");

    // The reopened controller opened the stored input again; removing it closes it.
    r.until("the stored input to reopen", |r| r.sink.inputs_open(MIC) >= 1);
    r.ctl.remove_input(id).unwrap();
    r.until("the capture stream to close", |r| r.sink.inputs_open(MIC) == 0);
    assert!(r.ctl.broadcast_view().inputs.is_empty());
}

#[test]
fn go_live_streams_the_pad_with_its_title_then_stops() {
    let (srv, port) = Server::start();
    let mut r = rig();
    let id = r.ctl.stream_profile_save(profile(port), Some(PASSWORD.into())).unwrap();
    r.ctl.stream_go_live(id).unwrap();
    assert_eq!(r.ctl.stream_go_live(id).unwrap_err().to_string(), "Already on air. Stop the stream first");
    r.until("live", |r| r.state() == "live");
    assert_eq!(r.ctl.broadcast_view().profile_id, Some(id));
    assert!(srv.lines()[0].starts_with("PUT /live "), "{:?}", srv.lines());

    r.ctl.play_pad(0).unwrap();
    assert_eq!(r.ctl.broadcast_view().title, "Morning Show");
    r.until("the title on the server", |_| srv.lines().iter().any(|l| l.contains("mode=updinfo") && l.contains("song=Morning%20Show")));
    r.until("Program audio", |r| r.ctl.broadcast_view().program_peak.l > 0.1);
    r.until("a second on air", |r| r.ctl.broadcast_view().elapsed_s >= 1);

    // A manual title wins until it is cleared.
    r.ctl.stream_set_title("Live from the studio");
    r.until("the manual title", |_| srv.lines().iter().any(|l| l.contains("song=Live%20from%20the%20studio")));
    r.ctl.stream_set_title("");
    assert_eq!(r.ctl.broadcast_view().title, "Morning Show");

    r.ctl.stream_stop();
    assert_eq!(r.state(), "idle");
    r.until("the source connection to end", |_| srv.done.load(Ordering::SeqCst) == 1);
    assert_eq!(r.ctl.broadcast_view().profile_id, None);

    let body = srv.bodies.lock().unwrap()[0].clone();
    let path = r.dir.path().join("got.mp3");
    std::fs::write(&path, &body).unwrap();
    let d = padvibe_lib::audio::decode::decode_file(&path).unwrap();
    assert_eq!((d.sample_rate, d.channels), (44100, 2));
    // The null device is pumped in 10 ms blocks with sleeps: slower than real time.
    assert!(d.frames > 44100 / 2, "only {} frames on air", d.frames);
    let peak = d.samples.iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!(peak > 0.2, "peak {peak}: the pad is not on air");
    r.until("idle sent", |r| r.em.broadcasts.lock().unwrap().last().is_some_and(|b| b.state == "idle"));
    let states: Vec<&str> = r.em.broadcasts.lock().unwrap().iter().map(|b| b.state).collect();
    assert!(states.contains(&"connecting") && states.contains(&"live") && states.last() == Some(&"idle"), "{states:?}");
    assert!(!everything_sent(&r).contains(PASSWORD));

    // The ring came back: going live again works.
    r.ctl.stream_go_live(id).unwrap();
    r.until("live again", |r| r.state() == "live" && srv.sources.load(Ordering::SeqCst) == 2);
    r.ctl.stream_stop();
}

#[test]
fn a_pad_off_air_is_not_streamed() {
    let (srv, port) = Server::start();
    let mut r = rig();
    r.ctl.set_pad_program(0, false, 1.0).unwrap();
    let id = r.ctl.stream_profile_save(profile(port), Some(PASSWORD.into())).unwrap();
    r.ctl.stream_go_live(id).unwrap();
    r.until("live", |r| r.state() == "live");
    r.ctl.play_pad(0).unwrap();
    r.until("the pad playing", |r| r.ctl.state_snapshot().banks[0].pads[0].position_seconds > 0.5);
    assert_eq!(r.ctl.broadcast_view().program_peak.l, 0.0);
    // Turned on while playing: it reaches air at once.
    r.ctl.set_pad_program(0, true, 1.0).unwrap();
    r.until("Program audio", |r| r.ctl.broadcast_view().program_peak.l > 0.1);
    r.ctl.stream_stop();
    r.until("stopped", |_| srv.done.load(Ordering::SeqCst) == 1);
}

#[test]
fn a_wrong_password_goes_back_to_idle_with_the_reason() {
    let (srv, port) = Server::start();
    let mut r = rig();
    let id = r.ctl.stream_profile_save(profile(port), Some("wrong".into())).unwrap();
    r.ctl.stream_go_live(id).unwrap();
    r.until("idle with an error", |r| {
        let v = r.ctl.broadcast_view();
        v.state == "idle" && v.error.as_deref().is_some_and(|e| e.contains("401"))
    });
    assert_eq!(srv.lines().len(), 1, "no retry after 401");
    // The ring is back, so a corrected password goes live.
    r.ctl.stream_profile_save(StreamProfile { id: Some(id), ..profile(port) }, Some(PASSWORD.into())).unwrap();
    r.ctl.stream_go_live(id).unwrap();
    r.until("live", |r| r.state() == "live");
    assert_eq!(r.ctl.broadcast_view().error, None);
    r.ctl.stream_stop();
}

#[test]
fn device_change_and_engine_restart_move_the_stream_and_shutdown_ends_it() {
    let (srv, port) = Server::start();
    let mut r = rig();
    let id = r.ctl.stream_profile_save(profile(port), Some(PASSWORD.into())).unwrap();
    r.ctl.stream_go_live(id).unwrap();
    r.until("live", |r| r.state() == "live" && srv.sources.load(Ordering::SeqCst) == 1);

    // A new main device makes a new tap: the streamer restarts on it and reconnects.
    r.ctl.select_global_device(Some(OTHER.into()));
    r.until("live on the new device", |r| r.state() == "live" && srv.sources.load(Ordering::SeqCst) == 2);
    assert!(logged(&r, "info", "Program tap re-taken"));
    r.ctl.play_pad(0).unwrap();
    r.until("Program audio from the new device", |r| r.ctl.broadcast_view().program_peak.l > 0.1);

    // Restart engine: the old ring dies with the old engine; the new engine's tap is taken.
    let old = r.ctl.replace_engine(engine(&r.sink));
    drop(old);
    r.until("live on the new engine", |r| r.state() == "live" && srv.sources.load(Ordering::SeqCst) == 3);
    assert_eq!(r.ctl.broadcast_view().profile_id, Some(id));

    // Shutdown (dropping the controller) ends the stream.
    let elsewhere = tempfile::tempdir().unwrap();
    let ctl = std::mem::replace(&mut r.ctl, open_ctl(elsewhere.path(), &r.sink, &r.em, &r.secrets));
    drop(ctl);
    let end = Instant::now() + TIMEOUT;
    while srv.done.load(Ordering::SeqCst) < 3 {
        assert!(Instant::now() < end, "source connections still open after shutdown");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64
}

fn logged(r: &Rig, level: &str, text: &str) -> bool {
    r.ctl.broadcast_view().log.iter().any(|e| e.level == level && e.msg.contains(text))
}

/// A source server that drops the first connection right after the login, then keeps the next.
fn dropping_server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for (n, sock) in l.incoming().flatten().enumerate() {
            std::thread::spawn(move || {
                let mut sock = sock;
                let mut buf = [0u8; 16384];
                let _ = sock.read(&mut buf);
                let _ = sock.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
                if n == 0 {
                    std::thread::sleep(Duration::from_millis(300));
                    return;
                }
                while sock.read(&mut buf).unwrap_or(0) > 0 {}
            });
        }
    });
    port
}

#[test]
fn stats_and_log_follow_the_stream_and_never_hold_the_password() {
    let (srv, port) = Server::start();
    let mut r = rig();
    let id = r.ctl.stream_profile_save(profile(port), Some(PASSWORD.into())).unwrap();
    let before = now_ms();
    r.ctl.stream_go_live(id).unwrap();
    r.until("live", |r| r.state() == "live");
    let at = r.ctl.broadcast_view().connected_at_ms.expect("connected");
    assert!(at >= before && at <= now_ms(), "{at} not in {before}..now");

    r.ctl.play_pad(0).unwrap();
    r.until("a measured send rate", |r| {
        let v = r.ctl.broadcast_view();
        v.kbps > 0.0 && v.bytes_sent > 0
    });
    r.ctl.stream_set_title("Live from the studio");
    r.ctl.stream_stop();
    let v = r.ctl.broadcast_view();
    assert_eq!((v.kbps, v.connected_at_ms, v.buffer_ms, v.reconnects), (0.0, None, 0.0, 0));
    assert!(v.bytes_sent > 0, "the total stays after stop");
    let place = format!("127.0.0.1:{port}/live");
    for (level, text) in [
        ("info", "Go live: Station".to_string()),
        ("info", format!("Connecting to {place}")),
        ("info", format!("Live on {place}")),
        ("info", "Title: Morning Show".into()),
        ("info", "Title: Live from the studio".into()),
        ("info", "Stop requested".into()),
        ("info", format!("Off air: {place}")),
    ] {
        assert!(logged(&r, level, &text), "{level} {text} not in {:?}", v.log);
    }
    assert!(v.log.iter().all(|e| e.t >= before && e.t <= now_ms()));
    r.until("stopped", |_| srv.done.load(Ordering::SeqCst) == 1);

    // A refused login: the reason is an error entry; neither password is anywhere.
    const WRONG: &str = "hunter2-not-it";
    r.ctl.stream_profile_save(StreamProfile { id: Some(id), ..profile(port) }, Some(WRONG.into())).unwrap();
    r.ctl.stream_go_live(id).unwrap();
    r.until("idle after 401", |r| r.state() == "idle" && logged(r, "error", "401"));
    r.ctl.tick();
    let sent = format!("{}{}", serde_json::to_string(&r.ctl.broadcast_view().log).unwrap(), everything_sent(&r));
    assert!(!sent.contains(PASSWORD) && !sent.contains(WRONG));

    r.ctl.broadcast_log_clear();
    assert!(r.ctl.broadcast_view().log.is_empty());
}

#[test]
fn a_dropped_connection_counts_a_reconnect() {
    let port = dropping_server();
    let mut r = rig();
    let id = r.ctl.stream_profile_save(profile(port), Some(PASSWORD.into())).unwrap();
    r.ctl.stream_go_live(id).unwrap();
    r.until("live again after a drop", |r| r.state() == "live" && r.ctl.broadcast_view().reconnects == 1);
    assert!(logged(&r, "warn", &format!("Reconnecting to 127.0.0.1:{port}/live")));
    assert!(logged(&r, "error", "server closed the connection"));
    r.ctl.stream_stop();
}

#[test]
fn the_log_keeps_the_last_200_entries() {
    let mut r = rig();
    for n in 0..250 {
        r.ctl.stream_set_title(&format!("T{n}"));
    }
    let log = r.ctl.broadcast_view().log;
    assert_eq!(log.len(), 200);
    assert_eq!((log[0].msg.as_str(), log[199].msg.as_str()), ("Title: T50", "Title: T249"));
}

#[test]
fn auto_connect_goes_live_with_the_last_profile_at_launch() {
    let (srv, port) = Server::start();
    let mut r = rig();
    r.ctl.auto_connect(); // off: nothing happens
    assert_eq!(r.state(), "idle");
    let id = r.ctl.stream_profile_save(profile(port), Some(PASSWORD.into())).unwrap();
    r.ctl.set_setting("autoConnect", "true").unwrap();
    r.ctl.auto_connect();
    assert!(r.em.notices.lock().unwrap().iter().any(|n| n.contains("Auto-connect failed")), "no profile went live yet");
    assert!(logged(&r, "error", "Auto-connect failed"));
    r.ctl.stream_go_live(id).unwrap();
    r.until("live", |r| r.state() == "live");
    r.ctl.stream_stop();
    r.until("stopped", |_| srv.done.load(Ordering::SeqCst) == 1);

    r.reopen();
    assert!(r.ctl.broadcast_view().auto_connect);
    r.ctl.auto_connect();
    r.until("live at launch", |r| r.state() == "live" && srv.sources.load(Ordering::SeqCst) == 2);
    assert!(logged(&r, "info", &format!("Auto-connect: going live with profile {id}")));
    r.ctl.stream_stop();
}

// ---------------------------------------------------------------- recording the Program mix

fn record_setup(r: &mut Rig, format: &str) -> std::path::PathBuf {
    let dir = r.dir.path().join("recordings");
    r.ctl.set_setting("recordDir", dir.to_str().unwrap()).unwrap();
    r.ctl.set_setting("recordFormat", format).unwrap();
    dir
}

fn recorded(r: &Rig) -> u64 {
    r.ctl.broadcast_view().record.elapsed_s
}

fn files(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut f: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    f.sort();
    f
}

/// A decodable stereo file of at least `seconds` that holds the tone.
fn assert_tone(path: &Path, seconds: f64) {
    let d = padvibe_lib::audio::decode::decode_file(path).unwrap();
    assert_eq!(d.channels, 2);
    let got = d.frames as f64 / d.sample_rate as f64;
    assert!(got >= seconds, "{got} s in {}", path.display());
    assert!(d.samples.iter().any(|s| s.abs() > 0.2), "silent: {}", path.display());
}

#[test]
fn records_without_going_live_and_stop_finalises_a_file_that_is_never_overwritten() {
    let mut r = rig();
    for format in ["wav", "mp3"] {
        let dir = record_setup(&mut r, format);
        for _ in 0..2 {
            r.ctl.record_start().unwrap();
            r.ctl.play_pad(0).unwrap();
            r.until("a second recorded", |r| recorded(r) >= 1);
            assert!(r.ctl.broadcast_view().record.recording);
            r.ctl.record_stop();
            r.until("saved", |r| logged(r, "info", &format!("Recording saved: {}", r.ctl.broadcast_view().record.file.unwrap())));
            r.ctl.stop_all();
        }
        assert_eq!(r.state(), "idle");
        let made: Vec<_> = files(&dir).into_iter().filter(|p| p.extension().unwrap() == format).collect();
        assert_eq!(made.len(), 2, "two recordings, two files: {made:?}");
        for f in made {
            assert!(f.file_name().unwrap().to_str().unwrap().starts_with("PadVibe 20"));
            assert_tone(&f, 0.9);
        }
    }
    assert_eq!(r.ctl.set_setting("recordFormat", "flac"), Err(CtlError::InvalidValue));
    assert_eq!(r.ctl.set_setting("recordBitrate", "100"), Err(CtlError::InvalidValue));
}

#[test]
fn recording_and_the_stream_run_together_and_stop_independently() {
    let (srv, port) = Server::start();
    let mut r = rig();
    let dir = record_setup(&mut r, "wav");
    let id = r.ctl.stream_profile_save(profile(port), Some(PASSWORD.into())).unwrap();
    r.ctl.stream_go_live(id).unwrap();
    r.until("live", |r| r.state() == "live");
    r.ctl.play_pad(0).unwrap();
    r.ctl.record_start().unwrap();
    r.until("a second recorded", |r| recorded(r) >= 1);
    assert_eq!(r.state(), "live");
    assert_eq!(srv.sources.load(Ordering::SeqCst), 1, "recording did not restart the stream");
    let sent = srv.bodies.lock().unwrap()[0].len();
    r.ctl.stream_stop();
    r.until("off air", |r| r.state() == "idle");
    assert!(sent > 0);
    let at = recorded(&r);
    r.until("still recording off air", |r| recorded(r) > at);
    r.ctl.record_stop();
    r.until("saved", |r| logged(r, "info", "Recording saved"));
    assert_tone(&files(&dir)[0], 1.0);
}

#[test]
fn quitting_finalises_the_recording() {
    let mut r = rig();
    let dir = record_setup(&mut r, "mp3");
    r.ctl.record_start().unwrap();
    r.ctl.play_pad(0).unwrap();
    r.until("a second recorded", |r| recorded(r) >= 1);
    r.reopen(); // drops the controller
    assert_tone(&files(&dir)[0], 0.9);
}

#[test]
fn a_main_device_change_continues_the_recording_in_a_new_file() {
    let mut r = rig();
    let dir = record_setup(&mut r, "wav");
    r.ctl.play_pad(0).unwrap(); // the system default is DEV
    r.until("playing", |r| r.ctl.broadcast_view().program_peak.l > 0.1);
    r.ctl.record_start().unwrap();
    r.until("a second recorded", |r| recorded(r) >= 1);
    r.ctl.select_global_device(Some(OTHER.into()));
    r.until("recording goes on from the new device", |r| recorded(r) >= 2 && files(&dir).len() == 2);
    r.ctl.record_stop();
    r.until("saved", |r| logged(r, "info", &r.ctl.broadcast_view().record.file.map_or("?".into(), |f| format!("saved: {f}"))));
    for f in files(&dir) {
        assert!(padvibe_lib::audio::decode::decode_file(&f).unwrap().frames > 0);
    }
}

/// A disk that fills up after a few kilobytes.
struct FullDisk(usize);

impl Write for FullDisk {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0 += b.len();
        if self.0 > 20_000 {
            return Err(std::io::Error::other("No space left on device"));
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl std::io::Seek for FullDisk {
    fn seek(&mut self, _: std::io::SeekFrom) -> std::io::Result<u64> {
        Ok(0)
    }
}

#[test]
fn a_write_error_stops_the_recording_with_a_notice_and_leaves_the_stream_on_air() {
    let (_srv, port) = Server::start();
    let mut r = rig();
    record_setup(&mut r, "wav");
    r.ctl.set_record_opener(Box::new(|_| Ok(Box::new(FullDisk(0)))));
    let id = r.ctl.stream_profile_save(profile(port), Some(PASSWORD.into())).unwrap();
    r.ctl.stream_go_live(id).unwrap();
    r.until("live", |r| r.state() == "live");
    r.ctl.play_pad(0).unwrap();
    r.ctl.record_start().unwrap();
    r.until("recording failed", |r| !r.ctl.broadcast_view().record.recording);
    let error = r.ctl.broadcast_view().record.error.expect("an error");
    assert!(error.contains("Recording stopped") && error.contains("No space left"), "{error}");
    assert!(r.em.notices.lock().unwrap().iter().any(|n| *n == error));
    assert_eq!(r.state(), "live");
    r.until("pad still playing", |r| r.ctl.broadcast_view().program_peak.l > 0.1);
}
