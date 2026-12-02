//! MIDI dispatch, MIDI learn and the MIDI device settings.
//!
//! The `MidiManager` lives on its own poller thread: enumerating ports can take seconds (CoreMIDI
//! initialisation), so it never runs on the controller tick. The controller sends it commands
//! (poll every 2 s by the injected clock, connect, disconnect, refresh) and drains its replies
//! and the parsed messages in `tick`, without waiting.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::JoinHandle;

use super::*;
use crate::midi::{MidiDeviceInfo, MidiManager, MidiMessage, MidiMsgKind, MidiPorts};
use crate::trigger_id::{encode, MidiKind};

const POLL_EVERY: Duration = Duration::from_secs(2);
/// A flood of messages cannot starve the rest of the tick; the rest wait for the next one.
const MESSAGES_PER_TICK: usize = 256;
const LEARN_CANCELLED: &str = "MIDI Learn cancelled: its pad or fader changed";

/// What MIDI Learn assigns: a pad index in the active bank or a fader index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LearnTarget {
    Pad(usize),
    Fader(usize),
}

/// A pending learn, with what identified its target when it started: the bank id and pad count
/// for a pad, the fader id for a fader. Any change cancels it rather than assign another target.
pub(super) struct Learn {
    target: LearnTarget,
    key: String,
    pads: usize,
}

enum Cmd {
    Poll,
    Connect(String),
    Disconnect,
    Stop,
}

/// The manager's state after a command, and the error of a failed connect.
struct Reply {
    devices: Vec<MidiDeviceInfo>,
    remembered: Option<String>,
    error: Option<String>,
}

/// The poller thread and its channels; dropping it stops and joins the thread.
pub(super) struct MidiLink {
    cmds: Sender<Cmd>,
    replies: Receiver<Reply>,
    messages: Receiver<MidiMessage>,
    thread: Option<JoinHandle<()>>,
    last_poll: Option<Instant>,
}

impl Drop for MidiLink {
    fn drop(&mut self) {
        let _ = self.cmds.send(Cmd::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run_poller(mut manager: MidiManager, cmds: Receiver<Cmd>, replies: Sender<Reply>) {
    while let Ok(cmd) = cmds.recv() {
        let error = match cmd {
            Cmd::Poll => {
                manager.poll();
                None
            }
            Cmd::Connect(name) => manager.connect(&name).err().map(|e| format!("Could not connect to {name}: {e}")),
            Cmd::Disconnect => {
                manager.disconnect();
                None
            }
            Cmd::Stop => return,
        };
        let reply = Reply { devices: manager.devices(), remembered: manager.remembered().map(String::from), error };
        if replies.send(reply).is_err() {
            return;
        }
    }
}

impl Controller {
    /// Starts MIDI on `ports`: the stored `midiDeviceName` is reconnected whenever present.
    pub fn attach_midi(&mut self, ports: Arc<dyn MidiPorts>) {
        let (mut manager, messages) = MidiManager::new(ports);
        manager.set_remembered(self.settings.midi_device_name.clone());
        let (cmds, cmd_rx) = channel();
        let (reply_tx, replies) = channel();
        let thread = std::thread::Builder::new()
            .name("midi-poller".into())
            .spawn(move || run_poller(manager, cmd_rx, reply_tx))
            .map_err(|e| tracing::error!("starting the midi thread failed: {e}"))
            .ok();
        self.midi = Some(MidiLink { cmds, replies, messages, thread, last_poll: None });
    }

    fn midi_send(&self, cmd: Cmd) {
        if let Some(link) = &self.midi {
            let _ = link.cmds.send(cmd);
        }
    }

    /// Connects (and remembers) a device. Asynchronous: the result arrives in `tick`; a failure
    /// is a notice and keeps the previous connection.
    pub fn midi_connect(&mut self, name: String) {
        self.midi_send(Cmd::Connect(name));
    }

    /// Closes the port and forgets the remembered device.
    pub fn midi_disconnect(&mut self) {
        self.midi_send(Cmd::Disconnect);
    }

    /// Lists the devices now instead of at the next 2 s poll.
    pub fn midi_refresh(&mut self) {
        self.midi_send(Cmd::Poll);
    }

    /// Called by `tick`: polls every 2 s, applies the poller's replies, drains messages.
    pub(super) fn tick_midi(&mut self, now: Instant) {
        self.check_learn();
        let Some(link) = &mut self.midi else { return };
        if since(now, link.last_poll) >= POLL_EVERY {
            link.last_poll = Some(now);
            let _ = link.cmds.send(Cmd::Poll);
        }
        let replies: Vec<Reply> = link.replies.try_iter().collect();
        let messages: Vec<MidiMessage> = link.messages.try_iter().take(MESSAGES_PER_TICK).collect();
        for r in replies {
            self.apply_midi_reply(r);
        }
        for m in messages {
            self.on_midi(m);
        }
    }

    fn apply_midi_reply(&mut self, r: Reply) {
        let devices: Vec<MidiDeviceView> =
            r.devices.into_iter().map(|d| MidiDeviceView { name: d.name, connected: d.connected }).collect();
        if devices != self.midi_devices {
            self.set_midi_devices(devices);
        }
        if r.remembered != self.settings.midi_device_name {
            self.settings.midi_device_name = r.remembered;
            self.saved("settings", self.storage.save_settings(&self.settings));
            self.dirty = true;
        }
        if let Some(e) = r.error {
            tracing::warn!("{e}");
            self.emitter.notice(&e);
        }
    }

    /// Dispatches one message (see the spec's MIDI section); a pending learn takes the first
    /// qualifying message instead.
    pub fn on_midi(&mut self, m: MidiMessage) {
        if matches!(m.kind, MidiMsgKind::NoteOff) {
            // Releases a `hold` pad on the note (a no-op for other pads).
            let id = encode(MidiKind::Note, m.channel, m.number);
            if let Some(i) = self.groups[self.active].pads.iter().position(|p| p.midi_note == Some(id)) {
                let _ = self.release_pad(i);
            }
            return;
        }
        let kind = match m.kind {
            MidiMsgKind::NoteOn => MidiKind::Note,
            MidiMsgKind::ControlChange => MidiKind::ControlChange,
            MidiMsgKind::ProgramChange => MidiKind::ProgramChange,
            _ => return,
        };
        let id = encode(kind, m.channel, m.number);
        if self.learn_capture(m, id) {
            return;
        }
        let pad = self.groups[self.active].pads.iter().position(|p| p.midi_note == Some(id));
        match (kind, pad) {
            (MidiKind::ControlChange, Some(i)) => {
                let _ = if m.value > 0 { self.play_pad(i) } else { self.release_pad(i) };
            }
            (MidiKind::ControlChange, None) => {
                let v = m.value as f64 / 127.0;
                for idx in 0..self.faders.len() {
                    if self.faders[idx].midi_cc == Some(id) {
                        let _ = self.update_fader_volume(idx, v);
                    }
                }
            }
            (_, Some(i)) => {
                let _ = self.play_pad(i);
            }
            (_, None) => {}
        }
    }

    /// Needs a connected MIDI device; replaces a pending learn.
    pub fn start_learn(&mut self, target: LearnTarget) -> CtlResult {
        if !self.midi_devices.iter().any(|d| d.connected) {
            return Err(CtlError::NoMidiDevice);
        }
        let learn = match target {
            LearnTarget::Pad(i) => {
                self.pad(i)?;
                let g = &self.groups[self.active];
                Learn { target, key: g.id.clone(), pads: g.pads.len() }
            }
            LearnTarget::Fader(idx) => {
                Learn { target, key: self.faders.get(idx).ok_or(CtlError::InvalidIndex)?.id.clone(), pads: 0 }
            }
        };
        self.learn = Some(learn);
        self.dirty = true;
        Ok(())
    }

    pub fn cancel_learn(&mut self) {
        if self.learn.take().is_some() {
            self.dirty = true;
        }
    }

    /// Cancels (with a notice) a learn whose pad or fader is no longer the one it started on.
    fn check_learn(&mut self) {
        let Some(l) = &self.learn else { return };
        let valid = match l.target {
            LearnTarget::Pad(i) => {
                let g = &self.groups[self.active];
                g.id == l.key && g.pads.len() == l.pads && i < l.pads
            }
            LearnTarget::Fader(idx) => self.faders.get(idx).is_some_and(|f| f.id == l.key),
        };
        if !valid {
            self.learn = None;
            self.emitter.notice(LEARN_CANCELLED);
            self.dirty = true;
        }
    }

    /// True when a pending learn took the message: for a pad a note-on, a program change or a
    /// CC with value > 0; for a fader any CC.
    fn learn_capture(&mut self, m: MidiMessage, id: i64) -> bool {
        self.check_learn();
        let Some(l) = &self.learn else { return false };
        let takes = match l.target {
            LearnTarget::Pad(_) => m.kind != MidiMsgKind::ControlChange || m.value > 0,
            LearnTarget::Fader(_) => m.kind == MidiMsgKind::ControlChange,
        };
        if !takes {
            return false;
        }
        let Some(l) = self.learn.take() else { return false };
        let r = match l.target {
            LearnTarget::Pad(i) => self.set_pad_midi(i, Some(id)),
            LearnTarget::Fader(_) => self.set_fader_midi(&l.key, Some(id)),
        };
        if r.is_ok() {
            self.emitter.midi_learned(l.target, id);
        }
        self.dirty = true;
        true
    }
}
