use padvibe_lib::midi::*;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct FakePorts {
    devices: Mutex<Vec<String>>,
    opened: Mutex<Vec<String>>,
    closed: Mutex<Vec<String>>,
    senders: Mutex<Vec<Sender<MidiMessage>>>,
}

struct FakeConn {
    name: String,
    ports: Arc<FakePorts>,
}

impl MidiConnection for FakeConn {}

impl Drop for FakeConn {
    fn drop(&mut self) {
        self.ports.closed.lock().unwrap().push(self.name.clone());
    }
}

struct FakeHandle(Arc<FakePorts>);

impl MidiPorts for FakeHandle {
    fn list(&self) -> Vec<String> {
        self.0.devices.lock().unwrap().clone()
    }
    fn connect(&self, name: &str, tx: Sender<MidiMessage>) -> Result<Box<dyn MidiConnection>, String> {
        if !self.list().iter().any(|d| d == name) {
            return Err(format!("no such port: {name}"));
        }
        self.0.opened.lock().unwrap().push(name.to_string());
        self.0.senders.lock().unwrap().push(tx);
        Ok(Box::new(FakeConn { name: name.to_string(), ports: self.0.clone() }))
    }
}

fn setup(devs: &[&str]) -> (Arc<FakePorts>, MidiManager, std::sync::mpsc::Receiver<MidiMessage>) {
    let fake = Arc::new(FakePorts::default());
    *fake.devices.lock().unwrap() = devs.iter().map(|s| s.to_string()).collect();
    let (m, rx) = MidiManager::new(Arc::new(FakeHandle(fake.clone())));
    (fake, m, rx)
}

fn set_devices(f: &FakePorts, devs: &[&str]) {
    *f.devices.lock().unwrap() = devs.iter().map(|s| s.to_string()).collect();
}

fn msg(kind: MidiMsgKind, channel: u8, number: u8, value: u8) -> Option<MidiMessage> {
    Some(MidiMessage { kind, channel, number, value })
}

#[test]
fn parse_note_cc_pc_and_aftertouch_pitchbend() {
    assert_eq!(parse(&[0x90, 60, 100]), msg(MidiMsgKind::NoteOn, 0, 60, 100));
    assert_eq!(parse(&[0x85, 61, 7]), msg(MidiMsgKind::NoteOff, 5, 61, 7));
    assert_eq!(parse(&[0xB2, 7, 127]), msg(MidiMsgKind::ControlChange, 2, 7, 127));
    assert_eq!(parse(&[0xCF, 9]), msg(MidiMsgKind::ProgramChange, 15, 9, 0));
    assert_eq!(parse(&[0xA1, 60, 33]), msg(MidiMsgKind::PolyAftertouch, 1, 60, 33));
    assert_eq!(parse(&[0xD3, 44]), msg(MidiMsgKind::ChannelAftertouch, 3, 0, 44));
    let pb = parse(&[0xE4, 0x7F, 0x7F]).unwrap();
    assert_eq!((pb.kind, pb.channel, pb.bend14()), (MidiMsgKind::PitchBend, 4, 16383));
    assert_eq!(parse(&[0xE0, 0x00, 0x40]).unwrap().bend14(), 8192);
    // running status / garbage / truncated
    assert_eq!(parse(&[]), None);
    assert_eq!(parse(&[60, 100]), None);
    assert_eq!(parse(&[0x90]), None);
    assert_eq!(parse(&[0x90, 60]), None);
    assert_eq!(parse(&[0xB0, 7]), None);
    assert_eq!(parse(&[0xC0]), None);
    assert_eq!(parse(&[0xE0, 1]), None);
}

#[test]
fn note_on_velocity_zero_is_note_off() {
    assert_eq!(parse(&[0x91, 64, 0]), msg(MidiMsgKind::NoteOff, 1, 64, 0));
}

#[test]
fn sysex_and_clock_ignored() {
    assert_eq!(parse(&[0xF0, 0x7E, 0x00, 0xF7]), None);
    assert_eq!(parse(&[0xF8]), None);
    assert_eq!(parse(&[0xFA]), None);
    assert_eq!(parse(&[0xFE]), None);
    assert_eq!(parse(&[0xF2, 1, 2]), None);
}

#[test]
fn poll_adds_and_removes_devices_without_refresh_button() {
    let (fake, mut m, _rx) = setup(&["A"]);
    assert_eq!(m.poll(), vec!["A"]);
    set_devices(&fake, &["A", "B"]);
    assert_eq!(m.poll(), vec!["A", "B"]);
    assert_eq!(m.devices().iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["A", "B"]);
    set_devices(&fake, &["B"]);
    assert_eq!(m.poll(), vec!["B"]);
    assert!(m.devices().iter().all(|d| !d.connected));
}

#[test]
fn remembered_device_reconnects_when_it_reappears() {
    let (fake, mut m, rx) = setup(&["Pad"]);
    m.set_remembered(Some("Pad".into()));
    m.poll();
    assert_eq!(*fake.opened.lock().unwrap(), vec!["Pad"]);
    assert!(m.devices()[0].connected);
    // unplug: connection dropped, nothing reconnects while absent
    set_devices(&fake, &[]);
    m.poll();
    assert_eq!(*fake.closed.lock().unwrap(), vec!["Pad"]);
    m.poll();
    assert_eq!(fake.opened.lock().unwrap().len(), 1);
    // replug: reconnects and messages flow
    set_devices(&fake, &["Pad"]);
    m.poll();
    assert_eq!(fake.opened.lock().unwrap().len(), 2);
    let m1 = parse(&[0x90, 60, 90]).unwrap();
    fake.senders.lock().unwrap().last().unwrap().send(m1).unwrap();
    assert_eq!(rx.try_recv().unwrap(), m1);
    // already connected: poll does not reopen
    m.poll();
    assert_eq!(fake.opened.lock().unwrap().len(), 2);
}

#[test]
fn disconnect_closes_port() {
    let (fake, mut m, _rx) = setup(&["Pad"]);
    m.connect("Pad").unwrap();
    assert!(fake.closed.lock().unwrap().is_empty());
    m.disconnect();
    assert_eq!(*fake.closed.lock().unwrap(), vec!["Pad"]);
    assert!(!m.devices()[0].connected);
    // explicit disconnect is not undone by the next poll
    m.poll();
    assert_eq!(fake.opened.lock().unwrap().len(), 1);
}

#[test]
fn connect_unknown_device_errors_and_switching_closes_previous() {
    let (fake, mut m, _rx) = setup(&["A", "B"]);
    assert!(m.connect("nope").is_err());
    m.connect("A").unwrap();
    m.connect("B").unwrap();
    assert_eq!(*fake.closed.lock().unwrap(), vec!["A"]);
    assert_eq!(m.remembered(), Some("B"));
}

#[test]
fn device_name_with_unicode_and_spaces_connects() {
    let name = "RØDECaster Pro II – Main 🎹";
    let (fake, mut m, _rx) = setup(&[name]);
    m.connect(name).unwrap();
    assert_eq!(*fake.opened.lock().unwrap(), vec![name]);
    assert!(m.devices()[0].connected);
}

#[test]
fn midir_ports_list_does_not_panic() {
    let p = MidirPorts::new();
    let _ = p.list(); // zero devices (or a refused CoreMIDI) is fine
}
