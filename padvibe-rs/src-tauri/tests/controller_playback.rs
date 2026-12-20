use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use padvibe_lib::api::diagnostics::PortStatus;
use padvibe_lib::audio::engine::{Engine, EngineEvent, EngineHandle, EngineSettings, STOPPED_BEFORE_START};
use padvibe_lib::audio::sink::{NullSinkFactory, SinkFactory};
use padvibe_lib::clock::{Clock, ManualClock};
use padvibe_lib::controller::{Controller, CtlError};
use padvibe_lib::model::{Fader, Pad, PadGroup};
use padvibe_lib::snapshot::{Emitter, MidiDeviceView, PadState, RecordingEmitter};
use padvibe_lib::storage::Storage;
use serde_json::Value;

const DEV: &str = "Null Output";
const RATE: u32 = 48000;
const TIMEOUT: Duration = Duration::from_secs(2);
const A: &str = "a b é.wav"; // spaces and unicode
const B: &str = "b.wav";
const C: &str = "c.wav";
const BAD: &str = "bad.wav";
const SAMPLE: f32 = 0.25;

/// Pad layout of bank 0 ("default"): 0 and 1 share A, 2 empty, 3 B, 4 missing file, 5 corrupt,
/// 6 C (background). Bank 1 ("g2"): pad 0 is B.
struct Rig {
    sink: Arc<NullSinkFactory>,
    engine: EngineHandle,
    ctl: Controller,
    em: Arc<RecordingEmitter>,
    clock: Arc<ManualClock>,
    dir: tempfile::TempDir,
}

fn write_wav(path: &Path, frames: usize) {
    let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..frames {
        w.write_sample(SAMPLE).unwrap();
    }
    w.finalize().unwrap();
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let p = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    for name in [A, B, C] {
        write_wav(&dir.path().join(name), 2 * RATE as usize);
    }
    std::fs::write(dir.path().join(BAD), b"this is not audio at all, just text pretending").unwrap();
    {
        let (storage, _) = Storage::open(&dir.path().join("db")).unwrap();
        let mut pads: Vec<Pad> = (1..=20).map(Pad::empty).collect();
        pads[0].path = Some(p(A));
        pads[1].path = Some(p(A));
        pads[3].path = Some(p(B));
        pads[4].path = Some(p("missing.wav"));
        pads[5].path = Some(p(BAD));
        pads[6].path = Some(p(C));
        pads[6].is_background = true;
        storage.save_group(&PadGroup { id: "default".into(), name: "Default".into(), pads }, 0).unwrap();
        let mut pads2: Vec<Pad> = (1..=20).map(Pad::empty).collect();
        pads2[0].path = Some(p(B));
        storage.save_group(&PadGroup { id: "g2".into(), name: "Two".into(), pads: pads2 }, 1).unwrap();
        storage.save_fader(&Fader { id: "f1".into(), name: "Music".into(), volume: 0.8, midi_cc: Some(7) }).unwrap();
    }
    let (storage, _) = Storage::open(&dir.path().join("db")).unwrap();
    let sink = Arc::new(NullSinkFactory::default());
    let engine = Engine::start(sink.clone() as Arc<dyn SinkFactory>, EngineSettings::default()).unwrap();
    let em = Arc::new(RecordingEmitter::default());
    let clock = Arc::new(ManualClock::default());
    let ctl = Controller::new(storage, engine.clone(), engine.events(), em.clone() as Arc<dyn Emitter>, clock.clone() as Arc<dyn Clock>)
        .unwrap();
    Rig { sink, engine, ctl, em, clock, dir }
}

impl Rig {
    /// Pumps the null device (adopting queued voices) and ticks until `cond` holds.
    fn until(&mut self, what: &str, cond: impl Fn(&Rig) -> bool) {
        let end = Instant::now() + TIMEOUT;
        loop {
            self.sink.pump(DEV, 0);
            self.ctl.tick();
            if cond(self) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Ticks (and pumps when `pump`) for `ms` of real time.
    fn settle(&mut self, ms: u64, pump: bool) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            if pump {
                self.sink.pump(DEV, 0);
            }
            self.ctl.tick();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn state(&self, i: usize) -> PadState {
        self.ctl.pad_state(i).unwrap()
    }

    fn voices(&self) -> usize {
        self.engine.snapshot().voices.len()
    }

    fn notices(&self) -> Vec<String> {
        self.em.notices.lock().unwrap().clone()
    }

    fn play_until_playing(&mut self, i: usize) {
        self.ctl.play_pad(i).unwrap();
        self.until("playing", |r| r.state(i) == PadState::Playing);
    }

    /// Plays `frames` of audio on the null device, then refreshes positions.
    fn advance_audio(&mut self, frames: usize) {
        let mut left = frames;
        while left > 0 {
            let n = left.min(4800);
            self.sink.pump(DEV, n);
            left -= n;
        }
        self.ctl.tick();
    }

    fn reopen_pad(&self, bank: usize, i: usize) -> Pad {
        let (s, _) = Storage::open(&self.dir.path().join("db")).unwrap();
        s.load_groups().unwrap()[bank].pads[i].clone()
    }

    fn position(&self, i: usize) -> f64 {
        let s = self.ctl.state_snapshot();
        s.banks[s.active_bank].pads[i].position_seconds
    }
}

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() < tol, "{a} != {b} (±{tol})");
}

#[test]
fn play_then_play_again_pauses_and_stores_cursor_then_resumes_there() {
    let mut r = rig();
    r.play_until_playing(0);
    r.advance_audio(RATE as usize / 2);
    close(r.position(0), 0.5, 0.01);

    r.ctl.play_pad(0).unwrap();
    assert_eq!(r.state(0), PadState::Paused);
    close(r.position(0), 0.5, 0.01);
    r.until("voice stopped", |r| r.voices() == 0);
    assert_eq!(r.state(0), PadState::Paused);
    close(r.position(0), 0.5, 0.01);

    r.play_until_playing(0);
    let v = &r.engine.snapshot().voices;
    assert_eq!(v.len(), 1);
    close(v[0].position_s, 0.5, 0.01);
}

#[test]
fn pause_cursor_is_corrected_by_voice_finished() {
    let mut r = rig();
    r.play_until_playing(0);
    r.ctl.play_pad(0).unwrap();
    let path = r.ctl.state_snapshot().banks[0].pads[0].path.clone().unwrap();
    // The finish that follows the pause's stop carries the authoritative cursor.
    r.ctl.handle_engine_event(EngineEvent::VoiceFinished { voice: 1, path, position_s: 0.75, ended: false });
    assert_eq!(r.state(0), PadState::Paused);
    close(r.position(0), 0.75, 1e-9);
}

#[test]
fn natural_end_returns_to_stopped_at_zero() {
    let mut r = rig();
    r.play_until_playing(3);
    r.advance_audio(2 * RATE as usize + 4800);
    r.until("ended", |r| r.state(3) == PadState::Stopped);
    assert_eq!(r.position(3), 0.0);
    assert!(r.notices().is_empty());
}

#[test]
fn stop_clears_stored_position() {
    let mut r = rig();
    r.play_until_playing(0);
    r.advance_audio(RATE as usize / 2);
    r.ctl.play_pad(0).unwrap();
    r.until("voice stopped", |r| r.voices() == 0);
    r.ctl.stop_pad(0).unwrap();
    assert_eq!(r.state(0), PadState::Stopped);
    assert_eq!(r.position(0), 0.0);

    r.play_until_playing(0);
    close(r.engine.snapshot().voices[0].position_s, 0.0, 0.01);
}

#[test]
fn two_pads_same_path_share_state() {
    let mut r = rig();
    r.ctl.play_pad(0).unwrap();
    assert_eq!(r.state(1), PadState::Starting);
    r.until("both playing", |r| r.state(0) == PadState::Playing && r.state(1) == PadState::Playing);
    r.ctl.play_pad(1).unwrap();
    assert_eq!((r.state(0), r.state(1)), (PadState::Paused, PadState::Paused));
}

#[test]
fn pad_with_no_path_does_nothing() {
    let mut r = rig();
    r.ctl.play_pad(2).unwrap();
    assert_eq!(r.state(2), PadState::Empty);
    r.settle(50, true);
    assert_eq!(r.voices(), 0);
    assert!(r.notices().is_empty());
}

#[test]
fn missing_file_clears_path_and_saves() {
    let mut r = rig();
    r.ctl.play_pad(4).unwrap();
    assert_eq!(r.state(4), PadState::Empty);
    assert_eq!(r.ctl.state_snapshot().banks[0].pads[4].path, None);
    assert_eq!(r.reopen_pad(0, 4).path, None);
    r.ctl.tick();
    let last = r.em.states.lock().unwrap().last().cloned().expect("a state was emitted");
    assert_eq!(last.banks[0].pads[4].path, None);
}

#[test]
fn play_marks_starting_until_voice_started() {
    let mut r = rig();
    r.ctl.play_pad(0).unwrap();
    assert_eq!(r.state(0), PadState::Starting);
    r.until("playing", |r| r.state(0) == PadState::Playing);
}

#[test]
fn repeat_trigger_while_starting_is_ignored() {
    let mut r = rig();
    r.ctl.play_pad(0).unwrap();
    r.ctl.play_pad(0).unwrap();
    r.ctl.play_pad(1).unwrap();
    assert_eq!(r.state(0), PadState::Starting);
    r.until("playing", |r| r.state(0) == PadState::Playing);
    r.settle(30, true);
    assert_eq!(r.voices(), 1);
}

#[test]
fn starting_expires_after_2s_without_confirmation() {
    let mut r = rig();
    // Decoded beforehand, so the start waits only on the device.
    r.engine.preload(vec![r.dir.path().join(A).to_string_lossy().into_owned()]);
    let end = Instant::now() + TIMEOUT;
    while r.engine.cache_bytes() == 0 {
        assert!(Instant::now() < end, "preload did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    r.ctl.play_pad(0).unwrap(); // never pumped: the device never adopts the voice
    r.clock.advance(Duration::from_millis(1900));
    r.ctl.tick();
    assert_eq!(r.state(0), PadState::Starting);
    r.clock.advance(Duration::from_millis(150));
    r.ctl.tick();
    assert_eq!(r.state(0), PadState::Stopped);
    assert_eq!(r.notices(), vec!["Audio device is slow to respond".to_string()]);
    // The pending voice was cancelled with stop_path: pumping now never starts it.
    r.settle(200, true);
    assert_eq!(r.voices(), 0);
    assert_eq!(r.state(0), PadState::Stopped);
    assert_eq!(r.notices().len(), 1, "the cancellation is silent");
}

#[test]
fn a_start_waiting_for_its_decode_is_not_cancelled_as_slow() {
    let mut r = rig();
    let a = r.dir.path().join(A).to_string_lossy().into_owned();
    r.engine.slow_decode(&a, Duration::from_millis(1000));
    r.ctl.play_pad(0).unwrap();
    r.settle(200, true); // the engine reports Decoding
    r.clock.advance(Duration::from_secs(3));
    r.ctl.tick();
    assert_eq!(r.state(0), PadState::Starting);
    assert!(r.notices().is_empty(), "{:?}", r.notices());
    r.settle(900, true);
    r.until("playing", |r| r.state(0) == PadState::Playing);
    assert_eq!(r.voices(), 1);
    assert!(r.notices().is_empty());
}

#[test]
fn a_wedged_device_still_expires_2s_after_the_decode_is_done() {
    let mut r = rig();
    let a = r.dir.path().join(A).to_string_lossy().into_owned();
    r.engine.slow_decode(&a, Duration::from_millis(300));
    r.ctl.play_pad(0).unwrap();
    r.settle(600, false); // decoded, but the device never runs its callback
    r.clock.advance(Duration::from_millis(1900));
    r.ctl.tick();
    assert_eq!(r.state(0), PadState::Starting);
    r.clock.advance(Duration::from_millis(150));
    r.ctl.tick();
    assert_eq!(r.state(0), PadState::Stopped);
    assert_eq!(r.notices(), vec!["Audio device is slow to respond".to_string()]);
    r.settle(200, true);
    assert_eq!(r.voices(), 0, "the cancelled start never plays");
}

#[test]
fn play_failed_clears_starting_and_emits_notice() {
    let mut r = rig();
    r.ctl.play_pad(5).unwrap();
    assert_eq!(r.state(5), PadState::Starting);
    r.until("failure handled", |r| r.state(5) == PadState::Stopped);
    let n = r.notices();
    assert_eq!(n.len(), 1, "{n:?}");
    assert!(n[0].starts_with("Could not play bad.wav"), "{n:?}");
}

#[test]
fn stopped_before_start_is_silent() {
    let mut r = rig();
    r.ctl.play_pad(0).unwrap();
    r.ctl.stop_pad(0).unwrap();
    assert_eq!(r.state(0), PadState::Stopped);
    r.settle(200, true);
    assert_eq!(r.voices(), 0);
    assert!(r.notices().is_empty());

    // A synthetic one while starting clears it without a notice.
    r.ctl.play_pad(3).unwrap();
    let path = r.ctl.state_snapshot().banks[0].pads[3].path.clone().unwrap();
    r.ctl.handle_engine_event(EngineEvent::PlayFailed { path, reason: STOPPED_BEFORE_START.into() });
    assert_eq!(r.state(3), PadState::Stopped);
    assert!(r.notices().is_empty());
}

#[test]
fn switch_tab_stops_all_and_ignores_plays_for_100ms() {
    let mut r = rig();
    r.play_until_playing(0);
    r.ctl.switch_tab(1).unwrap();
    assert_eq!(r.ctl.state_snapshot().active_bank, 1);
    r.until("voices stopped", |r| r.voices() == 0);

    r.clock.advance(Duration::from_millis(50));
    r.ctl.play_pad(0).unwrap();
    assert_eq!(r.state(0), PadState::Stopped);
    r.clock.advance(Duration::from_millis(60));
    r.ctl.play_pad(0).unwrap();
    assert_eq!(r.state(0), PadState::Starting);
}

#[test]
fn stop_all_stops_everything() {
    let mut r = rig();
    r.ctl.play_pad(0).unwrap();
    r.ctl.play_pad(3).unwrap();
    r.until("both playing", |r| r.state(0) == PadState::Playing && r.state(3) == PadState::Playing);
    r.advance_audio(4800);
    r.ctl.stop_all();
    assert_eq!((r.state(0), r.state(3)), (PadState::Stopped, PadState::Stopped));
    r.until("voices stopped", |r| r.voices() == 0);
    assert_eq!((r.position(0), r.position(3)), (0.0, 0.0));
}

#[test]
fn bad_indexes_are_errors_not_panics() {
    let mut r = rig();
    for i in [20, 9999, usize::MAX] {
        assert_eq!(r.ctl.play_pad(i), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.stop_pad(i), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.seek_pad(i, 0.5), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.skip_pad(i, 5.0), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.restart_pad(i), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.update_pad_volume(i, 0.5), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.pad_state(i), Err(CtlError::InvalidIndex));
    }
    for i in [2, usize::MAX] {
        assert_eq!(r.ctl.switch_tab(i), Err(CtlError::InvalidIndex));
    }
    assert_eq!(r.ctl.update_pad_volume(0, f64::NAN), Err(CtlError::InvalidValue));
    assert_eq!(r.ctl.seek_pad(0, f64::INFINITY), Err(CtlError::InvalidValue));
}

/// Pre-limiter level of the last left sample after pumping `frames` frames (the bus ends in `tanh`).
fn level(r: &Rig, frames: usize) -> f32 {
    let mut last = Vec::new();
    let mut left = frames;
    while left > 0 {
        let n = left.min(256);
        last = r.sink.pump(DEV, n);
        left -= n;
    }
    last[last.len() - 2].atanh()
}

#[test]
fn update_pad_volume_persists_and_applies_live() {
    let mut r = rig();
    r.play_until_playing(3);
    let before = level(&r, 4800);
    assert!(before > 0.1, "{before}");
    r.ctl.update_pad_volume(3, 0.5).unwrap();
    // gain = position^3 = 0.125; wait for the command to reach the callback and the glide to settle
    let end = Instant::now() + TIMEOUT;
    loop {
        std::thread::sleep(Duration::from_millis(1));
        let ratio = level(&r, 256) / before;
        if (ratio - 0.125).abs() < 1e-3 {
            break;
        }
        assert!(Instant::now() < end, "gain ratio {ratio} never reached 0.125");
    }
    assert_eq!(r.ctl.state_snapshot().banks[0].pads[3].volume, 0.5);
    assert_eq!(r.reopen_pad(0, 3).volume, 0.5);
}

#[test]
fn volume_persistence_is_throttled_to_250ms() {
    let mut r = rig();
    let ms = |r: &Rig, n| r.clock.advance(Duration::from_millis(n));
    r.ctl.update_pad_volume(3, 0.1).unwrap();
    assert_eq!(r.reopen_pad(0, 3).volume, 0.1);
    ms(&r, 10);
    r.ctl.update_pad_volume(3, 0.2).unwrap();
    r.ctl.tick();
    assert_eq!(r.reopen_pad(0, 3).volume, 0.1);
    ms(&r, 100);
    r.ctl.update_pad_volume(3, 0.3).unwrap();
    r.ctl.tick();
    assert_eq!(r.reopen_pad(0, 3).volume, 0.1);
    ms(&r, 150); // 260 ms after the first save
    r.ctl.tick();
    assert_eq!(r.reopen_pad(0, 3).volume, 0.3);
}

#[test]
fn state_emission_is_coalesced_to_30_per_second() {
    let mut r = rig();
    r.ctl.tick();
    r.em.states.lock().unwrap().clear();
    for ms in 0..1000 {
        r.ctl.update_master_volume(ms as f64 / 1000.0).unwrap();
        r.ctl.tick();
        r.clock.advance(Duration::from_millis(1));
    }
    let n = r.em.states.lock().unwrap().len();
    assert!((25..=30).contains(&n), "{n} state events in one second");
    r.clock.advance(Duration::from_millis(40));
    r.ctl.tick();
    assert_eq!(r.em.states.lock().unwrap().last().unwrap().master_volume, 0.999);
    r.clock.advance(Duration::from_millis(40));
    r.ctl.tick();
    assert_eq!(r.em.states.lock().unwrap().len(), n + 1, "nothing changed, nothing emitted");
}

#[test]
fn transport_is_20hz_only_while_playing() {
    let mut r = rig();
    let ticks = |r: &mut Rig, n| {
        for _ in 0..n {
            r.clock.advance(Duration::from_millis(10));
            r.ctl.tick();
        }
    };
    ticks(&mut r, 10);
    // One transport rides along with the first state; after that idle sends none.
    let settled = r.em.transports.lock().unwrap().len();
    assert!(settled <= 1, "{settled} transport events at start");
    ticks(&mut r, 100);
    assert_eq!(r.em.transports.lock().unwrap().len(), settled, "idle sends no periodic transport");

    r.play_until_playing(0);
    r.em.transports.lock().unwrap().clear();
    ticks(&mut r, 100);
    let n = r.em.transports.lock().unwrap().len();
    assert!((19..=21).contains(&n), "{n} transport events in one second");

    r.ctl.stop_all();
    r.until("controller saw the voices go", |r| r.ctl.transport_snapshot().active_voices == 0);
    let n = r.em.transports.lock().unwrap().len();
    ticks(&mut r, 50);
    let t = r.em.transports.lock().unwrap();
    assert_eq!(t.len(), n, "nothing after playing stopped");
    let last = t.last().unwrap();
    assert_eq!((last.active_voices, last.urgency), (0, "normal"));
    assert_eq!(last.pads[0].state, PadState::Stopped);
}

#[test]
fn urgency_is_normal_at_idle() {
    let r = rig();
    let t = r.ctl.transport_snapshot();
    assert_eq!((t.active_voices, t.urgency, t.remaining_seconds), (0, "normal", 0.0));
    assert_eq!(t.formatted_remaining, "00:00");
    assert_eq!(t.pads.len(), 20);
}

#[test]
fn transport_timer_ignores_background_voices() {
    let mut r = rig();
    r.play_until_playing(6); // background
    let t = r.ctl.transport_snapshot();
    assert_eq!((t.active_voices, t.urgency, t.remaining_seconds), (1, "normal", 0.0));
    r.play_until_playing(3);
    r.advance_audio(RATE as usize / 2);
    let t = r.ctl.transport_snapshot();
    close(t.remaining_seconds, 1.5, 0.01);
    assert_eq!((t.active_voices, t.urgency, t.formatted_remaining.as_str()), (2, "blink", "00:02"));
}

#[test]
fn rapid_trigger_storm_never_creates_duplicate_voices() {
    let mut r = rig();
    for _ in 0..100 {
        r.ctl.play_pad(0).unwrap();
    }
    r.until("playing", |r| r.state(0) == PadState::Playing);
    r.settle(30, true);
    assert_eq!(r.voices(), 1);
}

/// Every object key path, arrays collapsed to their elements (`banks[].pads[].name`).
fn keys(v: &Value, prefix: &str, out: &mut std::collections::BTreeSet<String>) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                let p = format!("{prefix}.{k}");
                out.insert(p.clone());
                keys(v, &p, out);
            }
        }
        Value::Array(a) => {
            for v in a {
                keys(v, &format!("{prefix}[]"), out);
            }
        }
        _ => {}
    }
}

fn golden_broadcast() -> Value {
    let golden: Value = serde_json::from_str(include_str!("fixtures/state_snapshot.golden.json")).unwrap();
    let mut b = golden["broadcast"].clone();
    b["profiles"][0]["id"] = Value::Null; // a new profile
    b
}

#[test]
fn state_snapshot_keys_match_golden() {
    let mut r = rig();
    r.ctl.set_midi_devices(vec![MidiDeviceView { name: "Pad".into(), connected: true }]);
    r.ctl.set_port_status(PortStatus::Running, PortStatus::Unavailable("port in use".into()));
    r.ctl.set_local_ip(Some("192.168.1.2".into()));
    r.ctl.set_log_path("/tmp/logs".into());
    r.ctl.set_startup_error(Some("boom".into()));
    // One stream profile and one input, so their keys are compared too.
    r.ctl.set_secret_store(Arc::new(padvibe_lib::controller::MemorySecrets::default()));
    let profile = serde_json::from_value(golden_broadcast()["profiles"][0].clone()).unwrap();
    r.ctl.stream_profile_save(profile, Some("pw".into())).unwrap();
    let input = serde_json::from_value(serde_json::json!({"id": null, "deviceName": "Mic", "channels": [0, null],
        "name": "Mic", "mute": false, "toProgram": true, "monitor": false, "talkover": true}))
    .unwrap();
    r.ctl.set_input(input).unwrap();
    r.ctl.stream_set_title("News"); // one log entry, so its keys are compared too
    r.until("devices listed", |r| !r.ctl.state_snapshot().audio_devices.is_empty());
    let got = serde_json::to_value(r.ctl.state_snapshot()).unwrap();
    let golden: Value = serde_json::from_str(include_str!("fixtures/state_snapshot.golden.json")).unwrap();
    let (mut a, mut b) = Default::default();
    keys(&got, "", &mut a);
    keys(&golden, "", &mut b);
    assert_eq!(a, b);
    assert_eq!(got["timerSocket"], serde_json::json!({"kind": "unavailable", "reason": "port in use"}));
    assert_eq!(got["http"], serde_json::json!({"kind": "running"}));
    assert_eq!(got["banks"][0]["pads"][0]["state"], "stopped");
    assert_eq!(got["banks"][0]["pads"][2]["state"], "empty");
    assert_eq!(got["engine"]["status"], "ready");
}

#[test]
fn transport_snapshot_keys_are_camel_case() {
    let r = rig();
    let t = serde_json::to_value(r.ctl.transport_snapshot()).unwrap();
    let mut k: Vec<_> = t.as_object().unwrap().keys().cloned().collect();
    k.sort();
    assert_eq!(k, ["activeVoices", "formattedRemaining", "pads", "remainingSeconds", "urgency"]);
    let mut p: Vec<_> = t["pads"][0].as_object().unwrap().keys().cloned().collect();
    p.sort();
    assert_eq!(p, ["durationSeconds", "positionSeconds", "state"]);
}

// ---- Task 11 review fixes ----

fn path_of(r: &Rig, i: usize) -> String {
    r.ctl.state_snapshot().banks[0].pads[i].path.clone().unwrap()
}

fn voice_id(r: &Rig) -> u64 {
    r.engine.snapshot().voices[0].voice
}

#[test]
fn end_while_paused_stops_at_zero() {
    let mut r = rig();
    r.play_until_playing(3);
    let v = voice_id(&r);
    r.ctl.play_pad(3).unwrap();
    assert_eq!(r.state(3), PadState::Paused);
    // The track ran out just as the pause was pressed.
    r.ctl.handle_engine_event(EngineEvent::VoiceFinished { voice: v, path: path_of(&r, 3), position_s: 2.0, ended: true });
    assert_eq!(r.state(3), PadState::Stopped);
    assert_eq!(r.position(3), 0.0);
}

#[test]
fn engine_death_clears_starting_notices_once_and_later_plays_fail_fast() {
    let mut r = rig();
    r.ctl.play_pad(0).unwrap(); // never pumped: stays Starting
    r.engine.inject_panic();
    r.until("engine death seen", |r| r.ctl.state_snapshot().engine.status == padvibe_lib::snapshot::EngineStatus::Error && r.state(0) == PadState::Stopped);
    r.settle(30, false);
    let n = r.notices();
    assert_eq!(n.len(), 1, "{n:?}");
    // A later trigger fails at once; it must not hang in Starting and expire as "slow".
    r.ctl.play_pad(3).unwrap();
    r.until("failure handled", |r| r.state(3) == PadState::Stopped);
    r.ctl.play_pad(0).unwrap();
    r.until("failure handled", |r| r.state(0) == PadState::Stopped);
    r.clock.advance(Duration::from_millis(2100));
    r.ctl.tick();
    assert_eq!(r.notices().len(), 1, "one notice for the death, none per failed play or as slow: {:?}", r.notices());
}

#[test]
fn vanished_file_that_is_still_playing_can_be_paused() {
    let mut r = rig();
    r.play_until_playing(3);
    std::fs::remove_file(path_of(&r, 3)).unwrap();
    r.ctl.play_pad(3).unwrap();
    assert_eq!(r.state(3), PadState::Paused);
    assert!(r.ctl.state_snapshot().banks[0].pads[3].path.is_some());
}

#[test]
fn flush_pending_persists_throttled_volumes_now() {
    let mut r = rig();
    r.ctl.update_pad_volume(3, 0.1).unwrap();
    r.clock.advance(Duration::from_millis(10));
    r.ctl.update_pad_volume(3, 0.2).unwrap();
    assert_eq!(r.reopen_pad(0, 3).volume, 0.1);
    r.ctl.flush_pending();
    assert_eq!(r.reopen_pad(0, 3).volume, 0.2);
}

#[test]
fn play_failed_for_an_unknown_path_is_not_tracked() {
    let mut r = rig();
    let before = r.ctl.tracked_paths();
    r.ctl.handle_engine_event(EngineEvent::PlayFailed { path: "/nowhere/x.wav".into(), reason: "nope".into() });
    assert_eq!(r.ctl.tracked_paths(), before);
}

#[test]
fn stale_voice_finished_does_not_stop_a_newer_play() {
    let mut r = rig();
    r.play_until_playing(3);
    let old = voice_id(&r);
    r.ctl.stop_pad(3).unwrap();
    r.until("old voice gone", |r| r.voices() == 0);
    r.play_until_playing(3);
    assert_ne!(voice_id(&r), old);
    r.ctl.handle_engine_event(EngineEvent::VoiceFinished { voice: old, path: path_of(&r, 3), position_s: 0.0, ended: true });
    assert_eq!(r.state(3), PadState::Playing);
}

#[test]
fn initial_play_volume_is_position_cubed() {
    let mut r = rig();
    r.ctl.update_pad_volume(3, 0.5).unwrap();
    r.play_until_playing(3);
    close(level(&r, 4800) as f64, (SAMPLE * 0.125) as f64, 1e-3);
}

#[test]
fn levels_snapshot_is_camel_case() {
    let l = padvibe_lib::snapshot::LevelsSnapshot { peak_l: 0.5, peak_r: 0.25, rms_l: 0.125, rms_r: 0.0625 };
    assert_eq!(serde_json::to_value(l).unwrap(), serde_json::json!({"peakL": 0.5, "peakR": 0.25, "rmsL": 0.125, "rmsR": 0.0625}));
}

#[test]
fn play_unanswered_by_a_dying_engine_does_not_block_later_starts() {
    let mut r = rig();
    r.ctl.play_pad(0).unwrap(); // never pumped: Starting, one play outstanding
    let ev = r.engine.events();
    r.engine.inject_panic();
    let end = Instant::now() + TIMEOUT;
    while !r.engine.snapshot().engine_dead {
        assert!(Instant::now() < end, "engine never died");
        std::thread::sleep(Duration::from_millis(1));
    }
    while ev.recv_timeout(Duration::from_millis(20)).is_ok() {} // the answer to that play is lost
    r.ctl.tick();
    assert_eq!(r.state(0), PadState::Stopped);
    r.ctl.play_pad(0).unwrap();
    r.until("failure handled", |r| r.state(0) == PadState::Stopped);
}

#[test]
fn a_cleared_missing_path_drops_its_bookkeeping() {
    let mut r = rig();
    r.play_until_playing(6);
    r.ctl.stop_pad(6).unwrap();
    let before = r.ctl.tracked_paths();
    std::fs::remove_file(path_of(&r, 6)).unwrap();
    r.ctl.play_pad(6).unwrap();
    assert_eq!(r.state(6), PadState::Empty);
    assert_eq!(r.ctl.tracked_paths(), before - 1);
}
