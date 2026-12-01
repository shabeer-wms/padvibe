//! MIDI input: message parsing, port abstraction and the device manager.
//! The midir callback only parses and sends on a channel; the app drains the receiver.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiMsgKind {
    NoteOn,
    NoteOff,
    ControlChange,
    ProgramChange,
    PolyAftertouch,
    ChannelAftertouch,
    PitchBend,
}

/// `channel` is 0-based. Field use per kind:
/// note/CC/poly aftertouch: `number` = data1, `value` = data2;
/// program change: `number` = program, `value` = 0;
/// channel aftertouch: `number` = 0, `value` = pressure;
/// pitch bend: `number` = LSB, `value` = MSB (see [`MidiMessage::bend14`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MidiMessage {
    pub kind: MidiMsgKind,
    pub channel: u8,
    pub number: u8,
    pub value: u8,
}

impl MidiMessage {
    /// 14-bit pitch-bend value (0..=16383, centre 8192).
    pub fn bend14(&self) -> u16 {
        ((self.value as u16 & 0x7F) << 7) | (self.number as u16 & 0x7F)
    }
}

/// Parses one raw MIDI message. SysEx, system common/realtime, running status
/// and truncated input yield `None`.
pub fn parse(bytes: &[u8]) -> Option<MidiMessage> {
    let status = *bytes.first()?;
    if !(0x80..0xF0).contains(&status) {
        return None;
    }
    let channel = status & 0x0F;
    let d1 = *bytes.get(1)?;
    let (kind, number, value) = match status >> 4 {
        0xC => (MidiMsgKind::ProgramChange, d1, 0),
        0xD => (MidiMsgKind::ChannelAftertouch, 0, d1),
        hi => {
            let d2 = *bytes.get(2)?;
            let kind = match hi {
                0x8 => MidiMsgKind::NoteOff,
                0x9 if d2 == 0 => MidiMsgKind::NoteOff,
                0x9 => MidiMsgKind::NoteOn,
                0xA => MidiMsgKind::PolyAftertouch,
                0xB => MidiMsgKind::ControlChange,
                _ => MidiMsgKind::PitchBend,
            };
            (kind, d1, d2)
        }
    };
    Some(MidiMessage { kind, channel, number, value })
}

/// An open input port. Dropping it closes the port.
pub trait MidiConnection: Send {}

pub trait MidiPorts: Send + Sync {
    fn list(&self) -> Vec<String>;
    fn connect(&self, name: &str, tx: Sender<MidiMessage>) -> Result<Box<dyn MidiConnection>, String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MidiDeviceInfo {
    pub name: String,
    pub connected: bool,
}

pub struct MidiManager {
    ports: Arc<dyn MidiPorts>,
    tx: Sender<MidiMessage>,
    conn: Option<(String, Box<dyn MidiConnection>)>,
    remembered: Option<String>,
}

impl MidiManager {
    pub fn new(ports: Arc<dyn MidiPorts>) -> (Self, Receiver<MidiMessage>) {
        let (tx, rx) = channel();
        (Self { ports, tx, conn: None, remembered: None }, rx)
    }

    /// Device to (re)connect to whenever it is present and nothing is connected.
    pub fn set_remembered(&mut self, name: Option<String>) {
        self.remembered = name;
    }

    pub fn remembered(&self) -> Option<&str> {
        self.remembered.as_deref()
    }

    /// Call every 2 s: drops a connection whose device vanished, reconnects the
    /// remembered device when present, returns the current device names.
    pub fn poll(&mut self) -> Vec<String> {
        let list = self.ports.list();
        if self.conn.as_ref().is_some_and(|(n, _)| !list.contains(n)) {
            self.conn = None;
        }
        if self.conn.is_none() {
            if let Some(name) = self.remembered.clone().filter(|n| list.contains(n)) {
                if let Err(e) = self.open(&name) {
                    tracing::debug!("midi reconnect to {name} failed: {e}");
                }
            }
        }
        list
    }

    pub fn connect(&mut self, name: &str) -> Result<(), String> {
        self.conn = None; // close the previous port first (a port may not be opened twice)
        self.open(name)?;
        self.remembered = Some(name.to_string());
        Ok(())
    }

    /// Closes the port and forgets the remembered device so `poll` does not undo it.
    pub fn disconnect(&mut self) {
        self.conn = None;
        self.remembered = None;
    }

    pub fn devices(&self) -> Vec<MidiDeviceInfo> {
        let current = self.conn.as_ref().map(|(n, _)| n.as_str());
        self.ports
            .list()
            .into_iter()
            .map(|name| MidiDeviceInfo { connected: current == Some(name.as_str()), name })
            .collect()
    }

    fn open(&mut self, name: &str) -> Result<(), String> {
        let c = self.ports.connect(name, self.tx.clone())?;
        self.conn = Some((name.to_string(), c));
        Ok(())
    }
}

/// Real implementation on midir. Errors (e.g. CoreMIDI unavailable) list as no devices.
pub struct MidirPorts;

impl MidirPorts {
    pub fn new() -> Self {
        Self
    }
}

impl Default for MidirPorts {
    fn default() -> Self {
        Self::new()
    }
}

struct MidirConn(#[allow(dead_code)] midir::MidiInputConnection<()>);
impl MidiConnection for MidirConn {}

impl MidiPorts for MidirPorts {
    fn list(&self) -> Vec<String> {
        match midir::MidiInput::new("padvibe-list") {
            Ok(input) => input.ports().iter().filter_map(|p| input.port_name(p).ok()).collect(),
            Err(_) => Vec::new(),
        }
    }

    fn connect(&self, name: &str, tx: Sender<MidiMessage>) -> Result<Box<dyn MidiConnection>, String> {
        let input = midir::MidiInput::new("padvibe").map_err(|e| e.to_string())?;
        let port = input
            .ports()
            .into_iter()
            .find(|p| input.port_name(p).is_ok_and(|n| n == name))
            .ok_or_else(|| format!("no such MIDI port: {name}"))?;
        let conn = input
            .connect(
                &port,
                "padvibe-in",
                move |_ts, bytes, _| {
                    if let Some(m) = parse(bytes) {
                        let _ = tx.send(m);
                    }
                },
                (),
            )
            .map_err(|e| e.to_string())?;
        Ok(Box::new(MidirConn(conn)))
    }
}
