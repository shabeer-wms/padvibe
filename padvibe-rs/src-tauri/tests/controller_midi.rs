//! MIDI dispatch, MIDI learn and the MIDI device settings on the controller. No hardware: a fake
//! `MidiPorts` stands in for midir, every wait is bounded.

use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use padvibe_lib::audio::engine::{Engine, EngineSettings};
use padvibe_lib::audio::sink::{NullSinkFactory, SinkFactory};
use padvibe_lib::clock::{Clock, ManualClock};
use padvibe_lib::controller::{Controller, CtlError, LearnTarget};
use padvibe_lib::midi::{MidiConnection, MidiMessage, MidiMsgKind, MidiPorts};
use padvibe_lib::model::{Fader, Pad, PadGroup};
use padvibe_lib::snapshot::{Emitter, MidiDeviceView, PadState, RecordingEmitter};
use padvibe_lib::storage::Storage;
use padvibe_lib::trigger_id::{encode, MidiKind};

const RATE: u32 = 48000;
const TIMEOUT: Duration = Duration::from_secs(3);

fn note(ch: u8, n: u8) -> i64 {
    encode(MidiKind::Note, ch, n)
}
fn cc(ch: u8, n: u8) -> i64 {
    encode(MidiKind::ControlChange, ch, n)
}
fn pc(ch: u8, n: u8) -> i64 {
    encode(MidiKind::ProgramChange, ch, n)
}
fn m(kind: MidiMsgKind, channel: u8, number: u8, value: u8) -> MidiMessage {
    MidiMessage { kind, channel, number, value }
}

// ---- fake ports ----

#[derive(Default)]
struct FakePorts {
    devices: Mutex<Vec<String>>,
    list_delay: Mutex<Duration>,
    closed: Mutex<Vec<String>>,
    senders: Mutex<Vec<Sender<MidiMessage>>>,
}

struct FakeConn(String, Arc<FakePorts>);
impl MidiConnection for FakeConn {}
impl Drop for FakeConn {
    fn drop(&mut self) {
        self.1.closed.lock().unwrap().push(self.0.clone());
    }
}

struct FakeHandle(Arc<FakePorts>);
impl MidiPorts for FakeHandle {
    fn list(&self) -> Result<Vec<String>, String> {
        let delay = *self.0.list_delay.lock().unwrap();
        std::thread::sleep(delay);
        Ok(self.0.devices.lock().unwrap().clone())
    }
    fn connect(&self, name: &str, tx: Sender<MidiMessage>) -> Result<Box<dyn MidiConnection>, String> {
        if !self.0.devices.lock().unwrap().iter().any(|d| d == name) {
            return Err(format!("no such port: {name}"));
        }
        self.0.senders.lock().unwrap().push(tx);
        Ok(Box::new(FakeConn(name.to_string(), self.0.clone())))
    }
}

// ---- rig ----

/// Bank 0 ("default", 8 pads): 0 = a.wav Note(0,60); 1 = b.wav Note(0,60) (shadowed);
/// 2 = c.wav PC(0,5); 3 = d.wav CC(0,20); 4..8 empty.
/// Bank 1 ("g2"): 0 = e.wav Note(0,61).
/// Faders (in order): f1 CC(0,7), f2 CC(0,7), f3 CC(0,8), f4 CC(0,20) (same as pad 3).
/// Pads 5 and 6 of bank 0 are linked to f1.
struct Rig {
    ctl: Controller,
    em: Arc<RecordingEmitter>,
    _clock: Arc<ManualClock>,
    dir: tempfile::TempDir,
    fake: Arc<FakePorts>,
}

fn write_wav(path: &Path) {
    let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..RATE {
        w.write_sample(0.25f32).unwrap();
    }
    w.finalize().unwrap();
}

fn rig_with(midi_device_name: Option<&str>) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let p = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    for name in ["a.wav", "b.wav", "c.wav", "d.wav", "e.wav"] {
        write_wav(&dir.path().join(name));
    }
    {
        let (storage, _) = Storage::open(&dir.path().join("db")).unwrap();
        let mut pads: Vec<Pad> = (1..=8).map(Pad::empty).collect();
        (pads[0].path, pads[0].midi_note) = (Some(p("a.wav")), Some(note(0, 60)));
        (pads[1].path, pads[1].midi_note) = (Some(p("b.wav")), Some(note(0, 60)));
        (pads[2].path, pads[2].midi_note) = (Some(p("c.wav")), Some(pc(0, 5)));
        (pads[3].path, pads[3].midi_note) = (Some(p("d.wav")), Some(cc(0, 20)));
        pads[5].fader_id = Some("f1".into());
        pads[6].fader_id = Some("f1".into());
        storage.save_group(&PadGroup { id: "default".into(), name: "Default".into(), pads }, 0).unwrap();
        let mut pads2: Vec<Pad> = (1..=4).map(Pad::empty).collect();
        (pads2[0].path, pads2[0].midi_note) = (Some(p("e.wav")), Some(note(0, 61)));
        storage.save_group(&PadGroup { id: "g2".into(), name: "Two".into(), pads: pads2 }, 1).unwrap();
        for (id, c) in [("f1", 7), ("f2", 7), ("f3", 8), ("f4", 20)] {
            storage.save_fader(&Fader { id: id.into(), name: id.into(), volume: 1.0, midi_cc: Some(cc(0, c)) }).unwrap();
        }
        if let Some(name) = midi_device_name {
            storage.set_setting("midiDeviceName", name).unwrap();
        }
    }
    let (storage, _) = Storage::open(&dir.path().join("db")).unwrap();
    let sink = Arc::new(NullSinkFactory::default());
    let engine = Engine::start(sink as Arc<dyn SinkFactory>, EngineSettings::default()).unwrap();
    let em = Arc::new(RecordingEmitter::default());
    let clock = Arc::new(ManualClock::default());
    let ctl =
        Controller::new(storage, engine.clone(), engine.events(), em.clone() as Arc<dyn Emitter>, clock.clone() as Arc<dyn Clock>)
            .unwrap();
    let fake = Arc::new(FakePorts::default());
    *fake.devices.lock().unwrap() = vec!["Pad".into(), "Other".into()];
    Rig { ctl, em, _clock: clock, dir, fake }
}

fn rig() -> Rig {
    rig_with(None)
}

impl Rig {
    fn attach(&mut self) {
        self.ctl.attach_midi(Arc::new(FakeHandle(self.fake.clone())));
    }

    fn until(&mut self, what: &str, cond: impl Fn(&Rig) -> bool) {
        let end = Instant::now() + TIMEOUT;
        loop {
            self.ctl.tick();
            if cond(self) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for: {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn connected(&self) -> Option<String> {
        self.ctl.state_snapshot().midi_devices.into_iter().find(|d| d.connected).map(|d| d.name)
    }

    /// Attaches the fake ports and connects "Pad" through the poller thread.
    fn connect(&mut self) {
        self.attach();
        self.until("devices listed", |r| !r.ctl.state_snapshot().midi_devices.is_empty());
        self.ctl.midi_connect("Pad".into());
        self.until("connected", |r| r.connected().as_deref() == Some("Pad"));
    }

    /// A connected device in the snapshot without the poller (for dispatch and learn tests).
    fn fake_connected(&mut self) {
        self.ctl.set_midi_devices(vec![MidiDeviceView { name: "Pad".into(), connected: true }]);
    }

    fn state(&self, bank: usize, i: usize) -> PadState {
        self.ctl.state_snapshot().banks[bank].pads[i].state
    }

    fn pad_midi(&self, i: usize) -> Option<i64> {
        self.ctl.state_snapshot().banks[0].pads[i].midi_note
    }

    fn fader(&self, id: &str) -> (f64, Option<i64>) {
        let f = self.ctl.state_snapshot().faders.into_iter().find(|f| f.id == id).unwrap();
        (f.volume, f.midi_cc)
    }

    fn learning(&self) -> bool {
        self.ctl.state_snapshot().learning
    }

    fn learned(&self) -> Vec<(LearnTarget, i64)> {
        self.em.learned.lock().unwrap().clone()
    }

    fn stored_midi_device(&self) -> Option<String> {
        let (s, _) = Storage::open(&self.dir.path().join("db")).unwrap();
        s.load_settings().unwrap().midi_device_name
    }

    fn all_stopped(&self) -> bool {
        self.ctl.state_snapshot().banks.iter().flat_map(|b| &b.pads).all(|p| p.state != PadState::Starting)
    }
}

// ---- dispatch ----

#[test]
fn note_on_triggers_first_matching_pad_in_current_bank_only() {
    let mut r = rig();
    r.ctl.on_midi(m(MidiMsgKind::NoteOn, 0, 60, 100));
    assert_eq!(r.state(0, 0), PadState::Starting);
    assert_eq!(r.state(0, 1), PadState::Stopped);
    // bank 1's pad is not in the current bank
    r.ctl.on_midi(m(MidiMsgKind::NoteOn, 0, 61, 100));
    assert_eq!(r.state(1, 0), PadState::Stopped);
    // same note, other channel: a different Trigger ID
    r.ctl.on_midi(m(MidiMsgKind::NoteOn, 1, 60, 100));
    assert_eq!(r.state(0, 1), PadState::Stopped);
}

#[test]
fn program_change_triggers_pad() {
    let mut r = rig();
    r.ctl.on_midi(m(MidiMsgKind::ProgramChange, 0, 5, 0));
    assert_eq!(r.state(0, 2), PadState::Starting);
}

#[test]
fn cc_matching_pad_with_value_gt_0_triggers_and_consumes() {
    let mut r = rig();
    r.ctl.on_midi(m(MidiMsgKind::ControlChange, 0, 20, 1));
    assert_eq!(r.state(0, 3), PadState::Starting);
    assert_eq!(r.fader("f4").0, 1.0, "the fader on the same CC is not reached");
}

#[test]
fn cc_matching_pad_with_value_0_consumes_without_triggering() {
    let mut r = rig();
    r.ctl.on_midi(m(MidiMsgKind::ControlChange, 0, 20, 0));
    assert_eq!(r.state(0, 3), PadState::Stopped);
    assert_eq!(r.fader("f4").0, 1.0, "the fader on the same CC is not reached");
}

#[test]
fn cc_otherwise_sets_every_matching_fader_to_value_over_127() {
    let mut r = rig();
    r.ctl.on_midi(m(MidiMsgKind::ControlChange, 0, 7, 64));
    let p = 64.0 / 127.0;
    assert_eq!(r.fader("f1").0, p);
    assert_eq!(r.fader("f2").0, p);
    assert_eq!(r.fader("f3").0, 1.0);
    // the position (not a gain) reaches the linked pads, like a mouse move of the fader
    let s = r.ctl.state_snapshot();
    assert_eq!(s.banks[0].pads[5].volume, p);
    assert_eq!(s.banks[0].pads[6].volume, p);
    r.ctl.on_midi(m(MidiMsgKind::ControlChange, 0, 7, 0));
    assert_eq!(r.fader("f1").0, 0.0);
    r.ctl.on_midi(m(MidiMsgKind::ControlChange, 0, 7, 127));
    assert_eq!(r.fader("f1").0, 1.0);
}

#[test]
fn note_off_ignored() {
    let mut r = rig();
    r.ctl.on_midi(m(MidiMsgKind::NoteOff, 0, 60, 0));
    r.ctl.on_midi(m(MidiMsgKind::NoteOff, 0, 60, 64));
    assert!(r.all_stopped());
}

#[test]
fn note_off_and_cc_0_release_a_hold_pad() {
    let mut r = rig();
    r.ctl.set_pad_play_mode(0, padvibe_lib::model::PlayMode::Hold).unwrap();
    r.ctl.on_midi(m(MidiMsgKind::NoteOn, 0, 60, 100));
    assert_eq!(r.state(0, 0), PadState::Starting);
    r.ctl.on_midi(m(MidiMsgKind::NoteOff, 0, 60, 0));
    assert_eq!(r.state(0, 0), PadState::Stopped);
    r.ctl.set_pad_play_mode(3, padvibe_lib::model::PlayMode::Hold).unwrap();
    r.ctl.on_midi(m(MidiMsgKind::ControlChange, 0, 20, 127));
    assert_eq!(r.state(0, 3), PadState::Starting);
    r.ctl.on_midi(m(MidiMsgKind::ControlChange, 0, 20, 0));
    assert_eq!(r.state(0, 3), PadState::Stopped);
}

#[test]
fn aftertouch_and_pitchbend_ignored() {
    let mut r = rig();
    r.ctl.on_midi(m(MidiMsgKind::PolyAftertouch, 0, 60, 100));
    r.ctl.on_midi(m(MidiMsgKind::ChannelAftertouch, 0, 0, 60));
    r.ctl.on_midi(m(MidiMsgKind::PitchBend, 0, 60, 7));
    r.ctl.on_midi(m(MidiMsgKind::PitchBend, 0, 5, 20));
    assert!(r.all_stopped());
    assert!(["f1", "f2", "f3", "f4"].iter().all(|f| r.fader(f).0 == 1.0));
}

// ---- learn ----

#[test]
fn learn_pad_takes_first_note_on_or_cc_value_gt_0() {
    let mut r = rig();
    r.fake_connected();
    r.ctl.start_learn(LearnTarget::Pad(4)).unwrap();
    assert!(r.learning());
    // not qualifying for a pad: still learning
    r.ctl.on_midi(m(MidiMsgKind::NoteOff, 2, 40, 0));
    r.ctl.on_midi(m(MidiMsgKind::ControlChange, 2, 40, 0));
    r.ctl.on_midi(m(MidiMsgKind::PitchBend, 2, 40, 0));
    assert!(r.learning());
    assert_eq!(r.pad_midi(4), None);
    r.ctl.on_midi(m(MidiMsgKind::NoteOn, 2, 40, 90));
    assert_eq!(r.pad_midi(4), Some(note(2, 40)));
    assert!(!r.learning());
    // a CC with value > 0
    r.ctl.start_learn(LearnTarget::Pad(4)).unwrap();
    r.ctl.on_midi(m(MidiMsgKind::ControlChange, 3, 41, 1));
    assert_eq!(r.pad_midi(4), Some(cc(3, 41)));
    // a program change
    r.ctl.start_learn(LearnTarget::Pad(4)).unwrap();
    r.ctl.on_midi(m(MidiMsgKind::ProgramChange, 15, 9, 0));
    assert_eq!(r.pad_midi(4), Some(pc(15, 9)));
    assert_eq!(
        r.learned(),
        vec![(LearnTarget::Pad(4), note(2, 40)), (LearnTarget::Pad(4), cc(3, 41)), (LearnTarget::Pad(4), pc(15, 9))]
    );
    // saved
    let (s, _) = Storage::open(&r.dir.path().join("db")).unwrap();
    assert_eq!(s.load_groups().unwrap()[0].pads[4].midi_note, Some(pc(15, 9)));
}

#[test]
fn learn_fader_takes_first_cc_any_value() {
    let mut r = rig();
    r.fake_connected();
    r.ctl.start_learn(LearnTarget::Fader(2)).unwrap();
    r.ctl.on_midi(m(MidiMsgKind::NoteOn, 0, 100, 90)); // not a CC: not learned
    r.ctl.on_midi(m(MidiMsgKind::ProgramChange, 0, 100, 0));
    assert!(r.learning());
    r.ctl.on_midi(m(MidiMsgKind::ControlChange, 4, 11, 0));
    assert!(!r.learning());
    assert_eq!(r.fader("f3"), (1.0, Some(cc(4, 11))));
    assert_eq!(r.learned(), vec![(LearnTarget::Fader(2), cc(4, 11))]);
}

#[test]
fn learn_consumes_the_message_without_triggering() {
    let mut r = rig();
    r.fake_connected();
    r.ctl.start_learn(LearnTarget::Pad(4)).unwrap();
    r.ctl.on_midi(m(MidiMsgKind::NoteOn, 0, 60, 100)); // pad 0's trigger
    assert_eq!(r.pad_midi(4), Some(note(0, 60)));
    assert!(r.all_stopped());
    r.ctl.start_learn(LearnTarget::Fader(2)).unwrap();
    r.ctl.on_midi(m(MidiMsgKind::ControlChange, 0, 7, 10)); // f1 and f2's CC
    assert_eq!(r.fader("f1").0, 1.0);
    assert_eq!(r.fader("f2").0, 1.0);
    assert_eq!(r.fader("f3").1, Some(cc(0, 7)));
    // the next message dispatches again
    r.ctl.on_midi(m(MidiMsgKind::NoteOn, 0, 60, 100));
    assert_eq!(r.state(0, 0), PadState::Starting);
}

#[test]
fn learn_cancel_and_replace() {
    let mut r = rig();
    r.fake_connected();
    r.ctl.start_learn(LearnTarget::Pad(4)).unwrap();
    r.ctl.cancel_learn();
    assert!(!r.learning());
    r.ctl.on_midi(m(MidiMsgKind::NoteOn, 0, 60, 100));
    assert_eq!(r.pad_midi(4), None);
    assert_eq!(r.state(0, 0), PadState::Starting);
    // replacing a pending learn
    r.ctl.start_learn(LearnTarget::Pad(4)).unwrap();
    r.ctl.start_learn(LearnTarget::Pad(7)).unwrap();
    r.ctl.on_midi(m(MidiMsgKind::NoteOn, 0, 30, 100));
    assert_eq!(r.pad_midi(4), None);
    assert_eq!(r.pad_midi(7), Some(note(0, 30)));
    assert!(!r.learning());
    // cancel with nothing pending is harmless
    r.ctl.cancel_learn();
    assert_eq!(r.learned(), vec![(LearnTarget::Pad(7), note(0, 30))]);
}

#[test]
fn learn_requires_connected_device() {
    let mut r = rig();
    assert_eq!(r.ctl.start_learn(LearnTarget::Pad(0)), Err(CtlError::NoMidiDevice));
    r.ctl.set_midi_devices(vec![MidiDeviceView { name: "Pad".into(), connected: false }]);
    assert_eq!(r.ctl.start_learn(LearnTarget::Fader(0)), Err(CtlError::NoMidiDevice));
    assert!(!r.learning());
    r.fake_connected();
    assert_eq!(r.ctl.start_learn(LearnTarget::Pad(99)), Err(CtlError::InvalidIndex));
    assert_eq!(r.ctl.start_learn(LearnTarget::Fader(99)), Err(CtlError::InvalidIndex));
    assert!(!r.learning());
    r.ctl.start_learn(LearnTarget::Pad(0)).unwrap();
    assert!(r.learning());
}

#[test]
fn learn_target_removed_mid_learn_is_cancelled() {
    let mut r = rig();
    r.fake_connected();
    // pad 7 shifts to 6 when pad 4 goes: the learn is cancelled, not applied to another pad
    r.ctl.start_learn(LearnTarget::Pad(7)).unwrap();
    r.ctl.remove_pad(4).unwrap();
    r.ctl.tick();
    assert!(!r.learning());
    r.ctl.on_midi(m(MidiMsgKind::NoteOn, 0, 30, 100));
    assert!(r.ctl.state_snapshot().banks[0].pads.iter().all(|p| p.midi_note != Some(note(0, 30))));
    // a fader deleted mid-learn (indices shift too)
    r.ctl.start_learn(LearnTarget::Fader(1)).unwrap();
    r.ctl.delete_fader("f1").unwrap();
    r.ctl.on_midi(m(MidiMsgKind::ControlChange, 0, 99, 5)); // cancelled before it is applied
    assert!(!r.learning());
    assert!(r.ctl.state_snapshot().faders.iter().all(|f| f.midi_cc != Some(cc(0, 99))));
    // a bank switch mid-learn
    r.ctl.start_learn(LearnTarget::Pad(0)).unwrap();
    r.ctl.switch_tab(1).unwrap();
    r.ctl.tick();
    assert!(!r.learning());
    assert!(r.learned().is_empty());
}

// ---- devices and wiring ----

#[test]
fn midi_device_persisted_after_connect_and_disconnect() {
    let mut r = rig();
    r.connect();
    assert_eq!(r.stored_midi_device().as_deref(), Some("Pad"));
    assert_eq!(r.ctl.state_snapshot().settings.midi_device_name.as_deref(), Some("Pad"));
    r.ctl.midi_disconnect();
    r.until("disconnected", |r| r.connected().is_none());
    assert_eq!(*r.fake.closed.lock().unwrap(), vec!["Pad"]);
    assert_eq!(r.stored_midi_device(), None);
    assert_eq!(r.ctl.state_snapshot().settings.midi_device_name, None);
}

#[test]
fn midi_connect_failure_is_a_notice_and_keeps_the_connection() {
    let mut r = rig();
    r.connect();
    r.ctl.midi_connect("Gone".into());
    r.until("notice", |r| !r.em.notices.lock().unwrap().is_empty());
    assert!(r.em.notices.lock().unwrap()[0].contains("Gone"));
    assert_eq!(r.connected().as_deref(), Some("Pad"));
    assert_eq!(r.stored_midi_device().as_deref(), Some("Pad"));
}

#[test]
fn remembered_device_read_at_startup() {
    let mut r = rig_with(Some("Pad"));
    r.attach();
    r.until("reconnected", |r| r.connected().as_deref() == Some("Pad"));
    // and refresh lists a hotplugged device at once
    r.fake.devices.lock().unwrap().push("New".into());
    r.ctl.midi_refresh();
    r.until("new device listed", |r| r.ctl.state_snapshot().midi_devices.iter().any(|d| d.name == "New"));
}

#[test]
fn tick_drains_messages_bounded() {
    let mut r = rig();
    r.connect();
    let tx = r.fake.senders.lock().unwrap().last().unwrap().clone();
    for _ in 0..256 {
        tx.send(m(MidiMsgKind::ControlChange, 0, 8, 10)).unwrap();
    }
    for _ in 0..10 {
        tx.send(m(MidiMsgKind::ControlChange, 0, 8, 100)).unwrap();
    }
    r.ctl.tick();
    assert_eq!(r.fader("f3").0, 10.0 / 127.0, "at most 256 messages per tick");
    r.ctl.tick();
    assert_eq!(r.fader("f3").0, 100.0 / 127.0);
}

#[test]
fn poller_thread_does_not_block_tick() {
    let mut r = rig();
    *r.fake.list_delay.lock().unwrap() = Duration::from_millis(500);
    r.attach();
    let t = Instant::now();
    r.ctl.tick();
    r.ctl.tick();
    assert!(t.elapsed() < Duration::from_millis(200), "tick waited on the device list: {:?}", t.elapsed());
    assert!(r.ctl.state_snapshot().midi_devices.is_empty());
    let t = Instant::now();
    r.ctl.midi_connect("Pad".into());
    r.ctl.midi_refresh();
    assert!(t.elapsed() < Duration::from_millis(200), "connect/refresh blocked: {:?}", t.elapsed());
    r.until("devices listed", |r| r.ctl.state_snapshot().midi_devices.len() == 2);
    r.until("connected", |r| r.connected().as_deref() == Some("Pad"));
}

#[test]
fn poller_stops_and_joins_on_drop() {
    let mut r = rig();
    r.connect();
    let before = Arc::strong_count(&r.fake);
    let Rig { ctl, fake, .. } = r;
    drop(ctl);
    // joined: the manager (and its open port) is gone the moment drop returns
    assert_eq!(*fake.closed.lock().unwrap(), vec!["Pad"]);
    assert!(Arc::strong_count(&fake) < before);
}
