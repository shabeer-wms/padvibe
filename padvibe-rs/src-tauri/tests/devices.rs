//! Device enumeration, selection, open recovery and stall handling, against test doubles.

use padvibe_lib::audio::devices::{number_devices, resolve_selection};
use padvibe_lib::audio::engine::{Engine, EngineEvent, EngineHandle, EngineSettings, PlayRequest, MAX_VOICES, STOPPED_BEFORE_START};
use padvibe_lib::audio::sink::{DeviceInfo, NullSinkFactory, OutputSink, RenderFn, SinkError, SinkFactory};
use padvibe_lib::model::FilterType;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, Receiver, Sender};

const TIMEOUT: Duration = Duration::from_secs(2);
const ALWAYS: usize = usize::MAX;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap()
}

/// A sink factory that can fail, hang or lose devices. Each open is a fresh null sink, so `pump`
/// runs the latest stream opened on a device name.
#[derive(Default)]
struct Faulty {
    /// (name, rate, channels); the first listed is the default.
    devices: Mutex<Vec<(String, u32, u16)>>,
    /// Opens left to fail per device (`ALWAYS`: every one).
    fails: Mutex<HashMap<String, usize>>,
    hang_open: Mutex<HashMap<String, Receiver<()>>>,
    /// Like `hang_open`, but once released the open goes on and succeeds (a late open).
    hang_open_ok: Mutex<HashMap<String, Receiver<()>>>,
    hang_close: Mutex<HashMap<String, Receiver<()>>>,
    /// The live sink's "device lost" flag per device.
    lost: Mutex<HashMap<String, Arc<AtomicBool>>>,
    nulls: Mutex<HashMap<String, Arc<NullSinkFactory>>>,
    /// Every open attempt: (name, channels asked for, when).
    opens: Mutex<Vec<(String, Option<u16>, Instant)>>,
    rebuilds: AtomicUsize,
    lists: AtomicUsize,
    /// Streams opened successfully, and how many of them are still open.
    opened: AtomicUsize,
    live: Arc<AtomicUsize>,
}

impl Faulty {
    fn new(devices: &[(&str, u32, u16)]) -> Arc<Self> {
        let f = Faulty::default();
        *lock(&f.devices) = devices.iter().map(|(n, r, c)| (n.to_string(), *r, *c)).collect();
        Arc::new(f)
    }

    fn fail_opens(&self, name: &str, times: usize) {
        lock(&self.fails).insert(name.into(), times);
    }

    /// Opens of `name` block until the returned sender is dropped.
    fn hang_opens(&self, name: &str) -> Sender<()> {
        let (tx, rx) = bounded(0);
        lock(&self.hang_open).insert(name.into(), rx);
        tx
    }

    /// Opens of `name` block until the returned sender is dropped, then succeed.
    fn hang_opens_then_succeed(&self, name: &str) -> Sender<()> {
        let (tx, rx) = bounded(0);
        lock(&self.hang_open_ok).insert(name.into(), rx);
        tx
    }

    /// Closing a `name` stream blocks until the returned sender is dropped.
    fn hang_closes(&self, name: &str) -> Sender<()> {
        let (tx, rx) = bounded(0);
        lock(&self.hang_close).insert(name.into(), rx);
        tx
    }

    /// The device disappears: it leaves the list and its open stream reports the loss.
    fn unplug(&self, name: &str) {
        lock(&self.devices).retain(|d| d.0 != name);
        if let Some(flag) = lock(&self.lost).get(name) {
            flag.store(true, SeqCst);
        }
    }

    fn plug(&self, name: &str, rate: u32, channels: u16) {
        lock(&self.devices).push((name.into(), rate, channels));
    }

    fn pump(&self, name: &str, frames: usize) -> Vec<f32> {
        let null = lock(&self.nulls).get(name).cloned();
        null.map(|n| n.pump(name, frames)).unwrap_or_default()
    }

    fn opens_of(&self, name: &str) -> Vec<(Option<u16>, Instant)> {
        lock(&self.opens).iter().filter(|o| o.0 == name).map(|o| (o.1, o.2)).collect()
    }
}

impl SinkFactory for Faulty {
    fn list(&self) -> Vec<DeviceInfo> {
        self.lists.fetch_add(1, SeqCst);
        lock(&self.devices)
            .iter()
            .enumerate()
            .map(|(i, (n, _, c))| DeviceInfo { id: 100 + i as i64, name: n.clone(), host_api: "Test".into(), channels: *c, is_default: i == 0 })
            .collect()
    }

    fn default_name(&self) -> Option<String> {
        lock(&self.devices).first().map(|d| d.0.clone())
    }

    fn rebuild(&self) {
        self.rebuilds.fetch_add(1, SeqCst);
    }

    fn open(&self, name: &str, buffer_frames: u32, channels: Option<u16>, sample_rate: Option<u32>, render: RenderFn) -> Result<Box<dyn OutputSink>, SinkError> {
        lock(&self.opens).push((name.into(), channels, Instant::now()));
        let gate = lock(&self.hang_open).get(name).cloned();
        if let Some(gate) = gate {
            let _ = gate.recv();
            return Err(SinkError::Open("released".into()));
        }
        let late = lock(&self.hang_open_ok).get(name).cloned();
        if let Some(gate) = late {
            let _ = gate.recv();
        }
        if let Some(n) = lock(&self.fails).get_mut(name).filter(|n| **n > 0) {
            if *n != ALWAYS {
                *n -= 1;
            }
            return Err(SinkError::Open("simulated failure".into()));
        }
        let (rate, ch) = lock(&self.devices).iter().find(|d| d.0 == name).map(|d| (d.1, d.2)).ok_or_else(|| SinkError::NotFound(name.into()))?;
        let null = Arc::new(NullSinkFactory::new(&[(name, rate, ch)]));
        let inner = null.open(name, buffer_frames, channels, sample_rate, render)?;
        let lost = Arc::new(AtomicBool::new(false));
        lock(&self.lost).insert(name.into(), lost.clone());
        lock(&self.nulls).insert(name.into(), null);
        let hang = lock(&self.hang_close).get(name).cloned();
        self.opened.fetch_add(1, SeqCst);
        self.live.fetch_add(1, SeqCst);
        Ok(Box::new(FaultySink { inner: Some(inner), lost, hang, live: self.live.clone() }))
    }
}

struct FaultySink {
    inner: Option<Box<dyn OutputSink>>,
    lost: Arc<AtomicBool>,
    hang: Option<Receiver<()>>,
    live: Arc<AtomicUsize>,
}

impl OutputSink for FaultySink {
    fn sample_rate(&self) -> u32 {
        self.inner.as_ref().unwrap().sample_rate()
    }
    fn channels(&self) -> u16 {
        self.inner.as_ref().unwrap().channels()
    }
    fn name(&self) -> String {
        self.inner.as_ref().unwrap().name()
    }
    fn failed(&self) -> bool {
        self.lost.load(SeqCst)
    }
}

impl Drop for FaultySink {
    fn drop(&mut self) {
        if let Some(gate) = &self.hang {
            let _ = gate.recv();
        }
        self.live.fetch_sub(1, SeqCst);
    }
}

struct Rig {
    f: Arc<Faulty>,
    h: EngineHandle,
    ev: Receiver<EngineEvent>,
    dir: tempfile::TempDir,
}

fn rig_with(f: Arc<Faulty>, deadline: Duration) -> Rig {
    let settings = EngineSettings { open_deadline: deadline, ..Default::default() };
    let h = Engine::start(f.clone() as Arc<dyn SinkFactory>, settings).unwrap();
    let ev = h.events();
    Rig { f, h, ev, dir: tempfile::tempdir().unwrap() }
}

fn rig(devices: &[(&str, u32, u16)]) -> Rig {
    rig_with(Faulty::new(devices), Duration::from_secs(5))
}

impl Rig {
    fn wav(&self, name: &str, rate: u32, frames: usize) -> String {
        let path = self.dir.path().join(name);
        write_wav(&path, rate, frames, 0.25);
        path.to_string_lossy().into_owned()
    }

    /// Next event within 2 s, calling `between` while waiting.
    fn next_with(&self, mut between: impl FnMut()) -> EngineEvent {
        let end = Instant::now() + TIMEOUT;
        while Instant::now() < end {
            between();
            if let Ok(e) = self.ev.recv_timeout(Duration::from_millis(1)) {
                return e;
            }
        }
        panic!("no engine event within 2 s");
    }

    fn next(&self) -> EngineEvent {
        self.next_with(|| {})
    }

    /// Next event other than `DevicesChanged`, `EngineError` and `Decoding` (enumeration, stall
    /// and decode noise).
    fn next_quiet(&self, mut between: impl FnMut()) -> EngineEvent {
        loop {
            match self.next_with(&mut between) {
                EngineEvent::DevicesChanged | EngineEvent::EngineError(_) | EngineEvent::Decoding { .. } | EngineEvent::Decoded { .. } | EngineEvent::OutputRate(_) => continue,
                e => return e,
            }
        }
    }

    /// Waits for `VoiceStarted(id)` while running `device`'s callback.
    fn started_on(&self, id: u64, device: &str) {
        match self.next_quiet(|| {
            self.f.pump(device, 0);
        }) {
            EngineEvent::VoiceStarted { voice, .. } if voice == id => {}
            e => panic!("expected VoiceStarted({id}) on {device}, got {e:?}"),
        }
    }

    fn play_on(&self, path: &str, device: Option<&str>) -> u64 {
        let mut q = req(path);
        q.device_name = device.map(str::to_string);
        self.h.play(q)
    }

    /// Every event until both plays of a missing file failed (the engine ran a full loop).
    fn barrier(&self) -> Vec<EngineEvent> {
        let missing = self.dir.path().join("barrier-missing.wav").to_string_lossy().into_owned();
        self.h.play(req(&missing));
        self.h.play(req(&missing));
        let (mut fails, mut other) = (0, Vec::new());
        while fails < 2 {
            match self.next() {
                EngineEvent::PlayFailed { path, .. } if path == missing => fails += 1,
                EngineEvent::DevicesChanged => {}
                e => other.push(e),
            }
        }
        other
    }

    /// Polls (up to 2 s) until `ok` holds.
    fn wait_for(&self, what: &str, ok: impl Fn() -> bool) {
        let end = Instant::now() + TIMEOUT;
        while !ok() {
            assert!(Instant::now() < end, "{what}: not within 2 s");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn wait_devices(&self, ok: impl Fn(&[DeviceInfo]) -> bool) -> Vec<DeviceInfo> {
        let end = Instant::now() + TIMEOUT;
        loop {
            let d = self.h.devices();
            if ok(&d) {
                return d;
            }
            assert!(Instant::now() < end, "device list not as expected within 2 s: {d:?}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn write_wav(path: &Path, rate: u32, frames: usize, value: f32) {
    let spec = hound::WavSpec { channels: 1, sample_rate: rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..frames {
        w.write_sample(value).unwrap();
    }
    w.finalize().unwrap();
}

fn req(path: &str) -> PlayRequest {
    PlayRequest {
        path: path.to_string(),
        device_name: None,
        volume: 1.0,
        looping: false,
        output_channels: None,
        filter_type: FilterType::None,
        filter_hz: 20000.0,
        start_seconds: 0.0,
        ..Default::default()
    }
}

fn info(name: &str, host: &str) -> DeviceInfo {
    DeviceInfo { id: 7, name: name.into(), host_api: host.into(), channels: 2, is_default: false }
}

fn names(d: &[DeviceInfo]) -> Vec<(i64, &str)> {
    d.iter().map(|d| (d.id, d.name.as_str())).collect()
}

#[test]
fn ids_are_sorted_by_name_and_renumbered() {
    let raw = vec![info("Speakers", "CoreAudio"), info("Aux", "CoreAudio"), info("Headphones", "CoreAudio")];
    assert_eq!(names(&number_devices(raw)), [(0, "Aux"), (1, "Headphones"), (2, "Speakers")]);

    // Through the engine: renumbered on every enumeration.
    let r = rig(&[("C", 48000, 2), ("A", 48000, 2), ("B", 48000, 2)]);
    let d = r.wait_devices(|d| d.len() == 3);
    assert_eq!(names(&d), [(0, "A"), (1, "B"), (2, "C")]);
    assert!(d[2].is_default, "the default flag follows the device");
    r.f.unplug("A");
    r.f.plug("BB", 48000, 2);
    r.h.refresh_devices();
    let d = r.wait_devices(|d| d.iter().any(|x| x.name == "BB"));
    assert_eq!(names(&d), [(0, "B"), (1, "BB"), (2, "C")]);
}

#[test]
fn duplicate_host_api_devices_filtered() {
    let raw = vec![info("Speakers", "CoreAudio"), info("Speakers", "Other API"), info("Aux", "CoreAudio"), info("Aux", "Other API")];
    let d = number_devices(raw);
    assert_eq!(names(&d), [(0, "Aux"), (1, "Speakers")]);
    assert!(d.iter().all(|x| x.host_api == "CoreAudio"), "the first-listed host API wins: {d:?}");
}

#[test]
fn open_fail_once_retries_after_200ms_then_succeeds() {
    let r = rig(&[("A", 48000, 2)]);
    let p = r.wav("a.wav", 48000, 48000);
    r.f.fail_opens("A", 1);
    let id = r.play_on(&p, Some("A"));
    r.started_on(id, "A");
    let opens = r.f.opens_of("A");
    assert_eq!(opens.len(), 2, "one failure, one retry");
    let gap = opens[1].1 - opens[0].1;
    assert!(gap >= Duration::from_millis(200) && gap < TIMEOUT, "retry after {gap:?}");
    assert_eq!(r.f.rebuilds.load(SeqCst), 0);
}

#[test]
fn open_fail_twice_while_idle_rebuilds_host_and_resolves_by_name() {
    let r = rig(&[("Main", 48000, 2), ("A", 48000, 2)]);
    let p = r.wav("a.wav", 48000, 48000);
    r.f.fail_opens("A", 2);
    let lists_before = r.f.lists.load(SeqCst);
    let id = r.play_on(&p, Some("A"));
    r.started_on(id, "A");
    assert_eq!(r.f.rebuilds.load(SeqCst), 1);
    assert!(r.f.lists.load(SeqCst) > lists_before, "re-resolved the name in a fresh list");
    assert_eq!(r.f.opens_of("A").len(), 3, "the third open is by name after the rebuild");
    assert!(r.f.opens_of("Main").is_empty(), "no fallback needed");
}

#[test]
fn open_fail_while_playing_falls_back_to_default_device_with_2_channels() {
    let r = rig(&[("Main", 48000, 4), ("A", 48000, 2), ("B", 48000, 2)]);
    let p = r.wav("a.wav", 48000, 48000);
    let a = r.play_on(&p, Some("A"));
    r.started_on(a, "A");
    r.f.fail_opens("B", ALWAYS);
    let b = r.play_on(&p, Some("B"));
    r.started_on(b, "Main");
    assert_eq!(r.f.rebuilds.load(SeqCst), 0, "no host rebuild while something plays");
    assert_eq!(r.f.opens_of("B").len(), 2);
    assert_eq!(r.f.opens_of("Main").iter().map(|o| o.0).collect::<Vec<_>>(), [Some(2)]);
    assert_eq!(r.f.pump("Main", 16).len(), 32, "the fallback stream is stereo");
    assert_eq!(r.h.snapshot().voices.len(), 2);
}

#[test]
fn device_removed_mid_play_reports_voices_stopped_and_engine_survives() {
    let r = rig(&[("A", 48000, 2), ("B", 48000, 2)]);
    let p = r.wav("a.wav", 48000, 48000);
    let id = r.play_on(&p, Some("A"));
    r.started_on(id, "A");
    r.f.pump("A", 256);
    r.f.unplug("A");
    let mut changed = false;
    loop {
        match r.next() {
            EngineEvent::DevicesChanged => changed = true,
            EngineEvent::VoiceFinished { voice, ended, position_s, .. } => {
                assert_eq!((voice, ended), (id, false));
                assert!(position_s > 0.0);
                break;
            }
            e => panic!("{e:?}"),
        }
    }
    if !changed {
        assert_eq!(r.next(), EngineEvent::DevicesChanged);
    }
    assert!(r.h.snapshot().voices.is_empty());
    let b = r.play_on(&p, Some("B"));
    r.started_on(b, "B");
    r.wait_devices(|d| names(d) == [(0, "B")]);
}

#[test]
fn no_devices_at_all_engine_starts_and_reports_engine_error() {
    let r = rig(&[]);
    match r.next() {
        EngineEvent::EngineError(m) => assert!(m.contains("no audio output"), "{m}"),
        e => panic!("{e:?}"),
    }
    let p = r.wav("a.wav", 48000, 4800);
    r.h.play(req(&p));
    match r.next() {
        EngineEvent::PlayFailed { path, reason } => assert_eq!((path.as_str(), reason.as_str()), (p.as_str(), "no audio output device")),
        e => panic!("{e:?}"),
    }
    let s = r.h.snapshot();
    assert!(!s.engine_dead && s.voices.is_empty());
    assert!(r.h.devices().is_empty());
}

#[test]
fn hanging_open_returns_within_deadline_and_emits_wedged() {
    let r = rig_with(Faulty::new(&[("A", 48000, 2), ("B", 48000, 2)]), Duration::from_millis(200));
    let p = r.wav("a.wav", 48000, 48000);
    let release = r.f.hang_opens("A");
    let t = Instant::now();
    r.play_on(&p, Some("A"));
    assert!(t.elapsed() < Duration::from_millis(50), "play blocked the caller for {:?}", t.elapsed());
    let (mut wedged, mut failed) = (false, false);
    while !(wedged && failed) {
        match r.next_quiet(|| {}) {
            EngineEvent::Wedged => wedged = true,
            EngineEvent::PlayFailed { path, reason } => {
                assert_eq!((path.as_str(), reason.as_str()), (p.as_str(), "output device not responding"));
                failed = true;
            }
            e => panic!("{e:?}"),
        }
    }
    assert!(t.elapsed() < Duration::from_secs(1), "wedge reported after {:?}", t.elapsed());
    // The engine keeps working on other devices meanwhile.
    let b = r.play_on(&p, Some("B"));
    r.started_on(b, "B");
    r.h.stop_path(&p);
    assert!(matches!(r.next_quiet(|| {}), EngineEvent::VoiceFinished { voice, .. } if voice == b));
    // While the stuck open is outstanding, the device fails at once instead of stacking threads.
    r.play_on(&p, Some("A"));
    match r.next_quiet(|| {}) {
        EngineEvent::PlayFailed { reason, .. } => assert_eq!(reason, "output device not responding"),
        e => panic!("{e:?}"),
    }
    assert_eq!(r.f.opens_of("A").len(), 1);
    // Once the stuck call returns, the device can be tried again.
    drop(release);
    lock(&r.f.hang_open).clear();
    let end = Instant::now() + TIMEOUT;
    loop {
        assert!(Instant::now() < end, "device A never usable again");
        let id = r.play_on(&p, Some("A"));
        match r.next_quiet(|| {
            r.f.pump("A", 0);
        }) {
            EngineEvent::VoiceStarted { voice, .. } if voice == id => break,
            EngineEvent::PlayFailed { .. } => std::thread::sleep(Duration::from_millis(5)),
            e => panic!("{e:?}"),
        }
    }
}

#[test]
fn hanging_close_does_not_block_the_engine_thread() {
    let r = rig_with(Faulty::new(&[("A", 48000, 2), ("B", 48000, 2)]), Duration::from_millis(200));
    let p = r.wav("a.wav", 48000, 48000);
    let release = r.f.hang_closes("A");
    let a = r.play_on(&p, Some("A"));
    r.started_on(a, "A");
    r.f.unplug("A"); // the engine closes A; the close hangs
    let t = Instant::now();
    let b = r.play_on(&p, Some("B"));
    let mut seen = Vec::new();
    loop {
        match r.next_with(|| {
            r.f.pump("B", 0);
        }) {
            EngineEvent::VoiceStarted { voice, .. } if voice == b => break,
            e => seen.push(e),
        }
    }
    assert!(t.elapsed() < Duration::from_millis(150), "engine stalled behind the close for {:?}", t.elapsed());
    let mut wedged = seen.contains(&EngineEvent::Wedged);
    while !wedged {
        wedged = r.next() == EngineEvent::Wedged;
    }
    drop(release);
}

#[test]
fn selection_resolves_by_name_then_id_with_10_retries_at_500ms() {
    let devs = || vec![DeviceInfo { id: 0, name: "Aux".into(), ..info("", "") }, DeviceInfo { id: 1, name: "Speakers".into(), ..info("", "") }];
    let mut sleeps = Vec::new();
    let mut calls = 0;
    // Enumeration comes up empty three times, then the name resolves (ids moved).
    let got = resolve_selection(
        Some("Speakers"),
        Some(0),
        || {
            calls += 1;
            if calls <= 3 { vec![] } else { devs() }
        },
        |d| sleeps.push(d),
    );
    assert_eq!(got.map(|d| d.name), Some("Speakers".into()));
    assert_eq!(sleeps, [Duration::from_millis(500); 3]);

    // A name that is gone falls back to the id.
    let got = resolve_selection(Some("Gone"), Some(0), devs, |_| panic!("no sleep needed"));
    assert_eq!(got.map(|d| d.name), Some("Aux".into()));
    // Neither resolves: None (the caller falls back to the default device).
    assert_eq!(resolve_selection(Some("Gone"), Some(9), devs, |_| {}), None);

    // Never any devices: gives up after 10 retries.
    let mut sleeps = 0;
    assert_eq!(resolve_selection(Some("Speakers"), None, Vec::new, |_| sleeps += 1), None);
    assert_eq!(sleeps, 10);
    // Nothing remembered: nothing to resolve, no waiting.
    assert_eq!(resolve_selection(None, None, || panic!("no enumeration needed"), |_| panic!()), None);
}

#[test]
fn voice_started_waits_for_the_device_callback() {
    let r = rig_with(Faulty::new(&[("A", 48000, 2)]), Duration::from_millis(300));
    let p = r.wav("a.wav", 48000, 48000);
    let id = r.play_on(&p, Some("A"));
    // Until the device callback runs, the voice is queued, not playing: no VoiceStarted.
    let other = r.barrier();
    assert!(other.is_empty(), "started before the callback ran: {other:?}");
    r.started_on(id, "A"); // runs the callback once

    // A stalled device: the callback never runs, so the voice never starts and is failed.
    let id2 = r.play_on(&p, Some("A"));
    let other = r.barrier();
    assert!(other.is_empty(), "nothing may start while the callback is stalled: {other:?}");
    let t = Instant::now();
    let mut failed = false;
    let mut finished = false;
    while !(failed && finished) {
        match r.next_quiet(|| {}) {
            EngineEvent::PlayFailed { reason, .. } => {
                assert_eq!(reason, "output device not responding");
                failed = true;
            }
            EngineEvent::VoiceFinished { voice, ended, .. } => {
                assert_eq!((voice, ended), (id, false));
                finished = true;
            }
            EngineEvent::EngineError(_) => {}
            e => panic!("{e:?}"),
        }
    }
    assert!(t.elapsed() < Duration::from_secs(1));
    assert!(r.h.snapshot().voices.iter().all(|v| v.voice != id2));
}

#[test]
fn stopped_voices_on_a_stalled_device_free_their_slots() {
    let r = rig_with(Faulty::new(&[("A", 48000, 2)]), Duration::from_millis(200));
    let p = r.wav("a.wav", 48000, 48000);
    for _ in 0..MAX_VOICES {
        r.play_on(&p, Some("A"));
    }
    r.h.play(PlayRequest { device_name: Some("A".into()), ..req(&p) });
    // The callback never runs: the 65th play is refused, the rest wait for the callback.
    let mut refused = 0;
    while refused == 0 {
        if let EngineEvent::PlayFailed { reason, .. } = r.next_quiet(|| {}) {
            assert_eq!(reason, "too many sounds playing");
            refused += 1;
        }
    }
    r.h.stop_all();
    let mut stopped = 0;
    while stopped < MAX_VOICES {
        match r.next_quiet(|| {}) {
            EngineEvent::PlayFailed { reason, .. } => {
                assert_eq!(reason, STOPPED_BEFORE_START);
                stopped += 1;
            }
            e => panic!("{e:?}"),
        }
    }
    // The stopped voices are still inside the stalled callback; the stall closes the device,
    // which frees every slot, and the next play opens it afresh.
    let t = Instant::now();
    loop {
        match r.next() {
            EngineEvent::EngineError(m) => {
                assert!(m.contains("stopped responding"), "{m}");
                break;
            }
            EngineEvent::DevicesChanged => {}
            e => panic!("{e:?}"),
        }
    }
    assert!(t.elapsed() < Duration::from_secs(1), "stall noticed after {:?}", t.elapsed());
    let id = r.play_on(&p, Some("A"));
    r.started_on(id, "A");
    assert!(r.f.opens_of("A").len() >= 2, "the stalled device was reopened");
}

#[test]
fn retain_rates_runs_on_device_close_and_rate_change() {
    let r = rig(&[("A", 44100, 2), ("B", 48000, 2)]);
    let p = r.wav("a.wav", 48000, 48000);
    let id = r.play_on(&p, Some("B"));
    r.started_on(id, "B");
    let original = r.h.cache_bytes();
    let id = r.play_on(&p, Some("A"));
    r.started_on(id, "A");
    let with_44k = r.h.cache_bytes();
    assert!(with_44k > original, "a 44.1 kHz copy is cached");
    r.f.unplug("A");
    loop {
        if let EngineEvent::VoiceFinished { voice, .. } = r.next() {
            assert_eq!(voice, id);
            break;
        }
    }
    let end = Instant::now() + TIMEOUT;
    while r.h.cache_bytes() != original {
        assert!(Instant::now() < end, "the 44.1 kHz copy outlived its device");
        std::thread::sleep(Duration::from_millis(1));
    }
    // A comes back at another rate: only that rate's copy is kept.
    r.f.plug("A", 32000, 2);
    let id = r.play_on(&p, Some("A"));
    r.started_on(id, "A");
    let with_32k = r.h.cache_bytes() - original;
    assert!(with_32k > 0 && with_32k < with_44k - original, "only the 32 kHz copy: {with_32k}");
}

#[test]
fn select_device_routes_new_voices_and_old_ones_keep_playing() {
    let r = rig(&[("A", 48000, 2), ("B", 48000, 2)]);
    let p = r.wav("a.wav", 48000, 48000);
    r.h.select_device(Some("A".into()));
    let old = r.h.play(req(&p));
    r.started_on(old, "A");
    r.h.select_device(Some("B".into()));
    let new = r.h.play(req(&p));
    r.started_on(new, "B");
    assert!(r.f.pump("A", 256).iter().any(|s| *s != 0.0), "the old voice still plays on A");
    assert!(r.f.pump("B", 256).iter().any(|s| *s != 0.0));
    assert_eq!(r.h.snapshot().voices.len(), 2);
    r.h.stop_path(&p);
    let mut done = Vec::new();
    while done.len() < 2 {
        if let EngineEvent::VoiceFinished { voice, ended, .. } = r.next() {
            assert!(!ended);
            done.push(voice);
        }
    }
    done.sort();
    assert_eq!(done, [old, new]);
    // No selection: the system default.
    r.h.select_device(None);
    let d = r.h.play(req(&p));
    r.started_on(d, "A");
}

#[test]
fn device_sort_ignores_case_and_breaks_ties_by_name() {
    let raw = vec![info("b", "X"), info("Alpha", "X"), info("a", "X"), info("B", "X"), info("zeta", "X"), info("Zed", "X")];
    assert_eq!(names(&number_devices(raw)), [(0, "a"), (1, "Alpha"), (2, "B"), (3, "b"), (4, "Zed"), (5, "zeta")]);
    // Names differing only by case are still two devices; exact repeats collapse.
    let raw = vec![info("Dock", "X"), info("dock", "X"), info("Dock", "Y")];
    assert_eq!(names(&number_devices(raw)), [(0, "Dock"), (1, "dock")]);
}

// ---- Fallback streams ----

/// A play to a device the system does not have lands on the default device (2 channels), after the
/// retry and one host rebuild.
#[test]
fn unknown_device_name_plays_on_the_default_device() {
    let r = rig(&[("Main", 48000, 4)]);
    let p = r.wav("a.wav", 48000, 48000);
    let id = r.play_on(&p, Some("Nope"));
    r.started_on(id, "Main");
    assert_eq!(r.f.opens_of("Nope").len(), 2, "tried, retried");
    assert_eq!(r.f.rebuilds.load(SeqCst), 1);
    assert_eq!(r.f.opens_of("Main").iter().map(|o| o.0).collect::<Vec<_>>(), [Some(2)]);
}

#[test]
fn fallback_failing_too_reports_play_failed() {
    let r = rig(&[("Main", 48000, 2)]);
    let p = r.wav("a.wav", 48000, 48000);
    r.f.fail_opens("Main", ALWAYS);
    r.play_on(&p, Some("Nope"));
    match r.next_quiet(|| {}) {
        EngineEvent::PlayFailed { path, reason } => {
            assert_eq!(path, p);
            assert!(reason.starts_with("cannot open output device"), "{reason}");
        }
        e => panic!("{e:?}"),
    }
    assert!(r.h.snapshot().voices.is_empty());
}

/// B is missing at the first play, so its play lands on the default device through a fallback
/// stream stored under B. Once B shows up in the list and the fallback carries no voice, the
/// fallback is closed and the next play opens B itself.
#[test]
fn idle_fallback_is_replaced_by_the_real_device_when_it_returns() {
    let r = rig(&[("Main", 48000, 2)]);
    let p = r.wav("a.wav", 48000, 48000);
    let first = r.play_on(&p, Some("B"));
    r.started_on(first, "Main"); // the fallback stream
    r.h.stop_path(&p);
    assert!(matches!(r.next_quiet(|| {}), EngineEvent::VoiceFinished { voice, .. } if voice == first));
    assert!(!r.f.pump("Main", 16).is_empty(), "the fallback stream is open");
    r.f.plug("B", 48000, 2);
    r.h.refresh_devices();
    r.wait_for("the idle fallback is closed", || r.f.pump("Main", 16).is_empty());
    let second = r.play_on(&p, Some("B"));
    r.started_on(second, "B");
    assert!(r.f.pump("B", 16).len() == 32);
}

#[test]
fn busy_fallback_is_not_closed_under_live_voices() {
    let r = rig(&[("Main", 48000, 2)]);
    let p = r.wav("a.wav", 48000, 48000);
    let first = r.play_on(&p, Some("B"));
    r.started_on(first, "Main");
    r.f.plug("B", 48000, 2);
    r.h.refresh_devices();
    r.wait_devices(|d| d.iter().any(|x| x.name == "B"));
    r.barrier(); // the engine has handled that enumeration
    assert!(!r.f.pump("Main", 16).is_empty(), "the fallback still carries the voice");
    assert_eq!(r.h.snapshot().voices.len(), 1);
    // Another play to B still shares the busy fallback.
    let second = r.play_on(&p, Some("B"));
    r.started_on(second, "Main");
    // Once both voices are gone, the next enumeration closes it and B opens for real.
    r.h.stop_path(&p);
    let mut done = 0;
    while done < 2 {
        if let EngineEvent::VoiceFinished { .. } = r.next_quiet(|| {}) {
            done += 1;
        }
    }
    r.h.refresh_devices();
    r.wait_for("the idle fallback is closed", || r.f.pump("Main", 16).is_empty());
    let third = r.play_on(&p, Some("B"));
    r.started_on(third, "B");
}

/// `select_device` retries a device whose fallback is idle and whose name is listed again.
#[test]
fn select_device_replaces_an_idle_fallback() {
    let r = rig(&[("Main", 48000, 2)]);
    let p = r.wav("a.wav", 48000, 48000);
    r.h.select_device(Some("B".into()));
    let first = r.h.play(req(&p));
    r.started_on(first, "Main");
    r.f.plug("B", 48000, 2);
    r.h.refresh_devices();
    r.wait_devices(|d| d.iter().any(|x| x.name == "B"));
    r.barrier();
    assert!(!r.f.pump("Main", 16).is_empty(), "busy: the fallback stays");
    r.h.stop_path(&p);
    assert!(matches!(r.next_quiet(|| {}), EngineEvent::VoiceFinished { voice, .. } if voice == first));
    r.h.select_device(Some("B".into()));
    r.wait_for("B opened by the selection", || !r.f.pump("B", 16).is_empty());
    r.wait_for("the fallback closed", || r.f.pump("Main", 16).is_empty());
    let second = r.h.play(req(&p));
    r.started_on(second, "B");
}

// ---- Changes made while a play waits for its device ----

fn open_gate_rig() -> (Rig, String, Sender<()>) {
    let r = rig(&[("A", 48000, 2)]);
    let p = r.wav("a.wav", 48000, 48000);
    let release = r.f.hang_opens_then_succeed("A");
    (r, p, release)
}

/// The last sample of a block, left channel.
fn last_left(block: &[f32]) -> f32 {
    block[block.len() - 2]
}

#[test]
fn fader_loop_and_seek_changes_reach_a_play_waiting_for_its_open() {
    let (r, p, release) = open_gate_rig();
    let id = r.play_on(&p, Some("A"));
    r.barrier(); // the play is queued behind the hanging open
    r.h.set_volume(&p, 0.25);
    r.h.set_looping(&p, true);
    r.h.seek_path(&p, 0.5);
    r.barrier();
    drop(release);
    r.started_on(id, "A");
    let v = r.h.snapshot().voices;
    assert_eq!(v.len(), 1);
    assert!(v[0].looping, "loop toggled while the open was pending");
    assert!((v[0].position_s - 0.5).abs() < 0.01, "seeked while the open was pending: {}", v[0].position_s);
    // The voice starts at the new gain (0.25 * a 0.25 clip), not at the old one.
    let out = r.f.pump("A", 2048);
    assert!((last_left(&out) - (0.25f32 * 0.25).tanh()).abs() < 1e-5, "{}", last_left(&out));
}

#[test]
fn filter_change_reaches_a_play_waiting_for_its_open() {
    let (r, p, release) = open_gate_rig();
    let id = r.play_on(&p, Some("A"));
    r.barrier();
    r.h.set_filter(&p, FilterType::HighPass, 1000.0);
    r.barrier();
    drop(release);
    r.started_on(id, "A");
    // A constant signal through a high-pass dies away.
    let out = r.f.pump("A", 4096);
    assert!(last_left(&out).abs() < 1e-3, "{}", last_left(&out));
}

#[test]
fn late_successful_open_after_abandonment_is_closed_and_plays_nothing() {
    let r = rig_with(Faulty::new(&[("A", 48000, 2)]), Duration::from_millis(200));
    let p = r.wav("a.wav", 48000, 48000);
    let release = r.f.hang_opens_then_succeed("A");
    r.play_on(&p, Some("A"));
    let (mut wedged, mut failed) = (false, false);
    while !(wedged && failed) {
        match r.next_quiet(|| {}) {
            EngineEvent::Wedged => wedged = true,
            EngineEvent::PlayFailed { reason, .. } => {
                assert_eq!(reason, "output device not responding");
                failed = true;
            }
            e => panic!("{e:?}"),
        }
    }
    drop(release); // the stuck open now succeeds, too late
    r.wait_for("the late stream opened", || r.f.opened.load(SeqCst) == 1);
    r.wait_for("the late stream was closed again", || r.f.live.load(SeqCst) == 0);
    assert!(r.f.pump("A", 16).is_empty(), "no stream is left running");
    let other = r.barrier();
    assert!(!other.iter().any(|e| matches!(e, EngineEvent::VoiceStarted { .. })), "{other:?}");
    assert!(r.h.snapshot().voices.is_empty());
    // The device is usable again, with a fresh stream.
    let id = r.play_on(&p, Some("A"));
    r.started_on(id, "A");
    assert_eq!(r.f.live.load(SeqCst), 1);
}

// ---- Close deadline ----

#[test]
fn a_stuck_close_wedges_and_blocks_reopening_until_it_returns() {
    let r = rig_with(Faulty::new(&[("A", 48000, 2)]), Duration::from_millis(200));
    let p = r.wav("a.wav", 48000, 48000);
    let release = r.f.hang_closes("A");
    let a = r.play_on(&p, Some("A"));
    r.started_on(a, "A");
    r.f.unplug("A"); // lost: the engine closes it, and the close hangs
    loop {
        if r.next_quiet(|| {}) == EngineEvent::Wedged {
            break;
        }
    }
    r.f.plug("A", 48000, 2);
    r.play_on(&p, Some("A"));
    match r.next_quiet(|| {}) {
        EngineEvent::PlayFailed { reason, .. } => assert_eq!(reason, "output device not responding"),
        e => panic!("{e:?}"),
    }
    assert_eq!(r.f.opens_of("A").len(), 1, "no second stream while the close is stuck");
    drop(release);
    lock(&r.f.hang_close).clear();
    let end = Instant::now() + TIMEOUT;
    loop {
        assert!(Instant::now() < end, "device A never usable again");
        let id = r.play_on(&p, Some("A"));
        match r.next_quiet(|| {
            r.f.pump("A", 0);
        }) {
            EngineEvent::VoiceStarted { voice, .. } if voice == id => break,
            EngineEvent::PlayFailed { .. } => std::thread::sleep(Duration::from_millis(5)),
            e => panic!("{e:?}"),
        }
    }
}

// ---- Clips that end at once ----

/// A clip shorter than a block, or started at its end, ends in the callback's first pass. The
/// reaper may not beat the announcement: it is `VoiceStarted`, then `VoiceFinished{ended: true}`.
#[test]
fn a_clip_ending_before_it_is_announced_still_starts_then_finishes() {
    let r = rig(&[("A", 48000, 2)]);
    let short = r.wav("short.wav", 48000, 100);
    let long = r.wav("long.wav", 48000, 48000);
    let stop = Arc::new(AtomicBool::new(false));
    let pumper = {
        let (f, stop) = (r.f.clone(), stop.clone());
        std::thread::spawn(move || {
            while !stop.load(SeqCst) {
                f.pump("A", 256); // a tight stand-in for the device callback
            }
        })
    };
    for i in 0..300 {
        let mut q = req(if i % 2 == 0 { &short } else { &long });
        q.device_name = Some("A".into());
        if i % 2 == 1 {
            q.start_seconds = 5.0; // past the end
        }
        let id = r.h.play(q);
        let mut started = false;
        loop {
            match r.next_quiet(|| {}) {
                EngineEvent::VoiceStarted { voice, .. } if voice == id => started = true,
                EngineEvent::VoiceFinished { voice, ended, .. } if voice == id => {
                    assert!(started, "play {i}: finished before it started");
                    assert!(ended, "play {i}");
                    break;
                }
                e => panic!("play {i}: {e:?}"),
            }
        }
    }
    stop.store(true, SeqCst);
    pumper.join().unwrap();
}

// ---- Engine going away ----

#[test]
fn shutdown_fails_plays_still_waiting_for_a_device_or_a_callback() {
    let r = rig(&[("A", 48000, 2), ("B", 48000, 2)]);
    let p = r.wav("a.wav", 48000, 48000);
    let release = r.f.hang_opens_then_succeed("B");
    r.play_on(&p, Some("B")); // waits behind the open
    let queued = r.play_on(&p, Some("A")); // queued in the device, its callback never runs
    r.barrier();
    let Rig { f, h, ev, dir } = r;
    drop(h);
    let mut failed = Vec::new();
    while let Ok(e) = ev.recv_timeout(Duration::from_millis(200)) {
        if let EngineEvent::PlayFailed { reason, .. } = e {
            failed.push(reason);
        }
    }
    assert_eq!(failed.len(), 2, "{failed:?}");
    assert!(failed.iter().all(|r| r.contains("engine stopped")), "{failed:?}");
    let _ = (queued, dir);
    drop(release);
    drop(f);
}

#[test]
fn engine_panic_fails_plays_still_waiting_for_a_device() {
    let r = rig(&[("A", 48000, 2), ("B", 48000, 2)]);
    let p = r.wav("a.wav", 48000, 48000);
    let release = r.f.hang_opens_then_succeed("B");
    r.play_on(&p, Some("B"));
    r.play_on(&p, Some("A"));
    r.barrier();
    r.h.inject_panic();
    let mut failed = Vec::new();
    let mut error = false;
    while failed.len() < 2 || !error {
        match r.next() {
            EngineEvent::PlayFailed { reason, .. } => failed.push(reason),
            EngineEvent::EngineError(m) if m.contains("engine stopped") => error = true,
            EngineEvent::DevicesChanged | EngineEvent::EngineError(_) | EngineEvent::Decoding { .. } | EngineEvent::Decoded { .. } | EngineEvent::OutputRate(_) => {}
            e => panic!("{e:?}"),
        }
    }
    assert!(failed.iter().all(|r| r.contains("engine stopped")), "{failed:?}");
    drop(release);
}
