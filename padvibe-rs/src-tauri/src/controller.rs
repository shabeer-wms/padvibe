//! The single source of truth for app semantics. The UI, keyboard, MIDI and HTTP all call these
//! methods; the app keeps one `Controller` behind `Arc<Mutex<_>>` and calls `tick` every ~10 ms.
//! Nothing here blocks: engine calls are channel sends and events are drained in `tick`.
//!
//! Playback state is keyed by file path (two pads with one path share it). A pad is `Starting`
//! from its trigger until the engine confirms (`VoiceStarted`) or refuses (`PlayFailed`); only
//! `handle_engine_event` turns a start into `Playing` or a finish into `Stopped`/a paused cursor.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;

use crate::api::diagnostics::PortStatus;
use crate::audio::engine::{EngineEvent, EngineHandle, EngineSettings, PlayRequest, VoiceInfo, STOPPED_BEFORE_START};
use crate::audio::sink::DeviceInfo;
use crate::audio::taper;
use crate::clock::Clock;
use crate::model::{Fader, Pad, PadGroup, Settings};
use crate::snapshot::*;
use crate::storage::{Storage, StorageError};
use crate::timer::{self, TimerVoice, Urgency};

pub use crate::snapshot::PadState;

/// A start the engine has not confirmed by then is cancelled.
const STARTING_EXPIRY: Duration = Duration::from_secs(2);
/// Plays are ignored this long after a tab switch.
const SWITCH_GUARD: Duration = Duration::from_millis(100);
/// At most one volume save per pad in this window (MIDI sends ~100 changes a second).
const VOLUME_SAVE_EVERY: Duration = Duration::from_millis(250);
/// `state` at most 30 times a second, `transport` 20 times a second while anything plays.
const STATE_EVERY: Duration = Duration::from_nanos(1_000_000_000 / 30);
const TRANSPORT_EVERY: Duration = Duration::from_millis(50);
const SLOW_DEVICE: &str = "Audio device is slow to respond";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CtlError {
    InvalidIndex,
    /// A non-finite number where a volume, fraction or offset was expected.
    InvalidValue,
}

impl std::fmt::Display for CtlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            CtlError::InvalidIndex => "Invalid index",
            CtlError::InvalidValue => "Invalid value",
        })
    }
}

impl std::error::Error for CtlError {}

pub type CtlResult<T = ()> = Result<T, CtlError>;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Phase {
    #[default]
    Stopped,
    Starting { voice: u64, since: Instant },
    Playing { voice: u64 },
    Paused,
}

/// Playback state of one path.
#[derive(Debug, Default)]
struct Track {
    phase: Phase,
    /// Live cursor while playing; the stored cursor otherwise (where the next play starts).
    position: f64,
    duration: f64,
    /// From the pad that last started it (excluded from the master timer).
    background: bool,
    /// Plays sent to the engine that have not been answered (`VoiceStarted` or `PlayFailed`).
    outstanding: u32,
}

/// Throttle bookkeeping for one pad's volume saves.
#[derive(Default)]
struct VolumeSave {
    last: Option<Instant>,
    pending: bool,
}

/// The one place a fader position becomes engine gain.
fn gain(position: f64) -> f32 {
    taper::position_to_gain(position as f32)
}

fn finite(v: f64) -> CtlResult<f64> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(CtlError::InvalidValue)
    }
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
}

fn since(now: Instant, then: Option<Instant>) -> Duration {
    then.map_or(Duration::MAX, |t| now.saturating_duration_since(t))
}

pub struct Controller {
    storage: Storage,
    engine: EngineHandle,
    events: Receiver<EngineEvent>,
    emitter: Arc<dyn Emitter>,
    clock: Arc<dyn Clock>,

    groups: Vec<PadGroup>,
    faders: Vec<Fader>,
    settings: Settings,
    active: usize,
    master_volume: f64,
    buffer_frames: u32,

    tracks: HashMap<String, Track>,
    /// Voices of the latest engine snapshot.
    voices: Vec<VoiceInfo>,
    devices: Vec<DeviceInfo>,
    engine_dead: bool,
    engine_error: Option<String>,
    switch_guard_until: Option<Instant>,
    // ponytail: keyed by (bank, pad) index; Task 12 must drop entries when it removes pads or banks.
    volume_saves: HashMap<(usize, usize), VolumeSave>,

    midi_devices: Vec<MidiDeviceView>,
    http: PortStatus,
    timer_socket: PortStatus,
    local_ip: Option<String>,
    log_path: String,
    learning: bool,
    startup_error: Option<String>,

    dirty: bool,
    last_state: Option<Instant>,
    last_transport: Option<Instant>,
    was_active: bool,
}

impl Controller {
    /// Loads banks, faders and settings from `storage` (an empty database gets the `Default`
    /// bank of 20 pads). `events` is the engine's event queue; the controller is its only reader.
    pub fn new(
        storage: Storage,
        engine: EngineHandle,
        events: Receiver<EngineEvent>,
        emitter: Arc<dyn Emitter>,
        clock: Arc<dyn Clock>,
    ) -> Result<Controller, StorageError> {
        let mut groups = storage.load_groups()?;
        if groups.is_empty() {
            let g = PadGroup { id: "default".into(), name: "Default".into(), pads: (1..=20).map(Pad::empty).collect() };
            storage.save_group(&g, 0)?;
            groups.push(g);
        }
        let faders = storage.load_faders()?;
        let settings = storage.load_settings()?;
        Ok(Controller {
            storage,
            engine,
            events,
            emitter,
            clock,
            groups,
            faders,
            settings,
            active: 0,
            master_volume: 1.0,
            buffer_frames: EngineSettings::default().buffer_frames,
            tracks: HashMap::new(),
            voices: Vec::new(),
            devices: Vec::new(),
            engine_dead: false,
            engine_error: None,
            switch_guard_until: None,
            volume_saves: HashMap::new(),
            midi_devices: Vec::new(),
            http: PortStatus::Running,
            timer_socket: PortStatus::Running,
            local_ip: None,
            log_path: String::new(),
            learning: false,
            startup_error: None,
            dirty: true,
            last_state: None,
            last_transport: None,
            was_active: false,
        })
    }

    // ---- pads ----

    fn pad(&self, i: usize) -> CtlResult<&Pad> {
        self.groups[self.active].pads.get(i).ok_or(CtlError::InvalidIndex)
    }

    pub fn pad_state(&self, i: usize) -> CtlResult<PadState> {
        Ok(self.state_of(self.pad(i)?))
    }

    fn state_of(&self, pad: &Pad) -> PadState {
        let Some(path) = &pad.path else { return PadState::Empty };
        match self.tracks.get(path).map(|t| t.phase) {
            None | Some(Phase::Stopped) => PadState::Stopped,
            Some(Phase::Starting { .. }) => PadState::Starting,
            Some(Phase::Playing { .. }) => PadState::Playing,
            Some(Phase::Paused) => PadState::Paused,
        }
    }

    /// Trigger: starts a stopped or paused path, pauses a playing one, ignores a starting one.
    pub fn play_pad(&mut self, i: usize) -> CtlResult {
        let pad = self.pad(i)?.clone();
        let now = self.clock.now();
        if self.switch_guard_until.is_some_and(|t| now < t) {
            return Ok(());
        }
        let Some(path) = pad.path.clone() else { return Ok(()) };
        if !Path::new(&path).exists() {
            tracing::warn!(%path, "pad file is missing; clearing the pad's path");
            self.groups[self.active].pads[i].path = None;
            self.save_pad(self.active, i);
            self.dirty = true;
            return Ok(());
        }
        let t = self.tracks.entry(path.clone()).or_default();
        match t.phase {
            Phase::Starting { .. } => return Ok(()),
            Phase::Playing { voice } => {
                // Pause: the cursor is corrected by the `VoiceFinished` this stop produces.
                self.engine.stop_path(&path);
                if let Some(v) = self.engine.snapshot().voices.iter().find(|v| v.voice == voice) {
                    t.position = v.position_s;
                }
                t.phase = Phase::Paused;
            }
            Phase::Stopped | Phase::Paused => {
                let voice = self.engine.play(PlayRequest {
                    path,
                    device_name: pad.device_name.clone(),
                    volume: gain(pad.volume),
                    looping: pad.is_looping,
                    output_channels: pad.output_channels.clone(),
                    filter_type: pad.filter_type,
                    filter_hz: pad.filter_frequency as f32,
                    start_seconds: t.position,
                });
                t.outstanding += 1;
                t.background = pad.is_background;
                t.phase = Phase::Starting { voice, since: now };
            }
        }
        self.dirty = true;
        Ok(())
    }

    /// Stops every voice of the pad's path and forgets its stored cursor.
    pub fn stop_pad(&mut self, i: usize) -> CtlResult {
        let Some(path) = self.pad(i)?.path.clone() else { return Ok(()) };
        self.engine.stop_path(&path);
        if let Some(t) = self.tracks.get_mut(&path) {
            t.phase = Phase::Stopped;
            t.position = 0.0;
        }
        self.dirty = true;
        Ok(())
    }

    pub fn stop_all(&mut self) {
        self.engine.stop_all();
        for t in self.tracks.values_mut() {
            t.phase = Phase::Stopped;
            t.position = 0.0;
        }
        self.dirty = true;
    }

    /// `fraction` of the duration, clamped to 0..=1.
    pub fn seek_pad(&mut self, i: usize, fraction: f64) -> CtlResult {
        let fraction = finite(fraction)?.clamp(0.0, 1.0);
        let Some(path) = self.pad(i)?.path.clone() else { return Ok(()) };
        let duration = self.tracks.get(&path).map_or(0.0, |t| t.duration);
        self.seek_to(&path, fraction * duration);
        Ok(())
    }

    /// Moves the cursor by `seconds` (the UI's ±5 s), clamped to the file.
    pub fn skip_pad(&mut self, i: usize, seconds: f64) -> CtlResult {
        let seconds = finite(seconds)?;
        let Some(path) = self.pad(i)?.path.clone() else { return Ok(()) };
        let (position, duration) = self.tracks.get(&path).map_or((0.0, 0.0), |t| (t.position, t.duration));
        self.seek_to(&path, (position + seconds).min(duration).max(0.0));
        Ok(())
    }

    pub fn restart_pad(&mut self, i: usize) -> CtlResult {
        let Some(path) = self.pad(i)?.path.clone() else { return Ok(()) };
        self.seek_to(&path, 0.0);
        Ok(())
    }

    /// A playing path seeks its voice; a stopped or paused one stores the cursor for its next play.
    fn seek_to(&mut self, path: &str, seconds: f64) {
        let t = self.tracks.entry(path.to_string()).or_default();
        match t.phase {
            Phase::Starting { .. } => return,
            Phase::Playing { .. } => self.engine.seek_path(path, seconds),
            Phase::Stopped | Phase::Paused => {}
        }
        t.position = seconds;
        self.dirty = true;
    }

    /// Stops all audio and shows bank `i`; plays are ignored for the next 100 ms.
    pub fn switch_tab(&mut self, i: usize) -> CtlResult {
        if i >= self.groups.len() {
            return Err(CtlError::InvalidIndex);
        }
        self.stop_all();
        self.active = i;
        self.switch_guard_until = Some(self.clock.now() + SWITCH_GUARD);
        Ok(())
    }

    // ---- volumes ----

    /// `v` is a fader position (clamped to 0..=1); applied live and saved (throttled).
    pub fn update_pad_volume(&mut self, i: usize, v: f64) -> CtlResult {
        let v = finite(v)?.clamp(0.0, 1.0);
        let pad = self.groups[self.active].pads.get_mut(i).ok_or(CtlError::InvalidIndex)?;
        pad.volume = v;
        if let Some(path) = &pad.path {
            self.engine.set_volume(path, gain(v));
        }
        self.save_volume(self.active, i);
        self.dirty = true;
        Ok(())
    }

    /// Not persisted (resets to 1.0 at startup, as before).
    pub fn update_master_volume(&mut self, v: f64) -> CtlResult {
        let v = finite(v)?.clamp(0.0, 1.0);
        self.master_volume = v;
        self.engine.set_master_volume(gain(v));
        self.dirty = true;
        Ok(())
    }

    fn save_volume(&mut self, bank: usize, i: usize) {
        let now = self.clock.now();
        let s = self.volume_saves.entry((bank, i)).or_default();
        if since(now, s.last) >= VOLUME_SAVE_EVERY {
            s.last = Some(now);
            s.pending = false;
            self.save_pad(bank, i);
        } else {
            s.pending = true;
        }
    }

    fn flush_volume_saves(&mut self, now: Instant) {
        let due: Vec<(usize, usize)> = self
            .volume_saves
            .iter()
            .filter(|(_, s)| s.pending && since(now, s.last) >= VOLUME_SAVE_EVERY)
            .map(|(k, _)| *k)
            .collect();
        for (bank, i) in due {
            self.volume_saves.insert((bank, i), VolumeSave { last: Some(now), pending: false });
            self.save_pad(bank, i);
        }
    }

    /// A failed write is logged and shown, never silently lost.
    fn save_pad(&self, bank: usize, i: usize) {
        let Some(g) = self.groups.get(bank) else { return };
        let Some(pad) = g.pads.get(i) else { return };
        if let Err(e) = self.storage.save_pad(&g.id, i, pad) {
            tracing::error!(error = %e, "saving a pad failed");
            self.emitter.notice(&format!("Could not save: {e}"));
        }
    }

    // ---- engine events and the tick ----

    pub fn handle_engine_event(&mut self, e: EngineEvent) {
        match e {
            EngineEvent::VoiceStarted { voice, path, duration_s } => {
                self.engine_error = None;
                let t = self.tracks.entry(path).or_default();
                t.outstanding = t.outstanding.saturating_sub(1);
                // A start we already gave up on (expired or stopped) is ignored: its stop is queued.
                if matches!(t.phase, Phase::Starting { voice: v, .. } if v == voice) {
                    t.phase = Phase::Playing { voice };
                    t.duration = duration_s;
                }
            }
            EngineEvent::VoiceFinished { voice, path, position_s, ended } => {
                let Some(t) = self.tracks.get_mut(&path) else { return };
                match t.phase {
                    Phase::Paused => t.position = position_s,
                    Phase::Playing { voice: v } if v == voice => {
                        t.phase = Phase::Stopped;
                        t.position = 0.0;
                        if !ended {
                            tracing::warn!(%path, "voice stopped by the engine");
                        }
                    }
                    _ => return,
                }
            }
            EngineEvent::PlayFailed { path, reason } => {
                let t = self.tracks.entry(path.clone()).or_default();
                t.outstanding = t.outstanding.saturating_sub(1);
                if matches!(t.phase, Phase::Starting { .. }) && t.outstanding == 0 {
                    t.phase = Phase::Stopped;
                }
                if reason != STOPPED_BEFORE_START {
                    tracing::warn!(%path, %reason, "play failed");
                    self.emitter.notice(&format!("Could not play {}: {reason}", file_name(&path)));
                }
            }
            EngineEvent::DevicesChanged => {} // `tick` compares the device list
            EngineEvent::EngineError(message) => {
                self.emitter.notice(&message);
                self.engine_error = Some(message);
            }
            EngineEvent::Wedged => {
                let message = "Audio device stopped responding".to_string();
                self.emitter.notice(&message);
                self.engine_error = Some(message);
            }
        }
        self.dirty = true;
    }

    /// Drains engine events, expires stale starts, saves throttled volumes, refreshes positions
    /// from the engine and emits `state`/`transport` per the coalescing policy.
    pub fn tick(&mut self) {
        while let Ok(e) = self.events.try_recv() {
            self.handle_engine_event(e);
        }
        let now = self.clock.now();
        self.expire_starts(now);
        self.flush_volume_saves(now);
        self.refresh_from_engine();
        self.flush(now);
    }

    fn expire_starts(&mut self, now: Instant) {
        let mut expired = false;
        for (path, t) in &mut self.tracks {
            if let Phase::Starting { since, .. } = t.phase {
                if now.saturating_duration_since(since) >= STARTING_EXPIRY {
                    tracing::warn!(%path, "no voice confirmation within 2 s; cancelling the start");
                    self.engine.stop_path(path); // a later trigger cannot stack a second voice
                    t.phase = Phase::Stopped;
                    expired = true;
                }
            }
        }
        if expired {
            self.emitter.notice(SLOW_DEVICE);
            self.dirty = true;
        }
    }

    fn refresh_from_engine(&mut self) {
        let snap = self.engine.snapshot();
        if snap.engine_dead && !self.engine_dead {
            self.engine_dead = true;
            for t in self.tracks.values_mut() {
                if matches!(t.phase, Phase::Starting { .. } | Phase::Playing { .. }) {
                    t.phase = Phase::Stopped;
                }
            }
            self.dirty = true;
        }
        for v in &snap.voices {
            if let Some(t) = self.tracks.get_mut(&v.path) {
                if t.phase == (Phase::Playing { voice: v.voice }) {
                    t.position = v.position_s;
                    t.duration = v.duration_s;
                }
            }
        }
        self.voices = snap.voices;
        let devices = self.engine.devices();
        if devices != self.devices {
            self.devices = devices;
            self.dirty = true;
        }
    }

    fn flush(&mut self, now: Instant) {
        if self.dirty && since(now, self.last_state) >= STATE_EVERY {
            self.dirty = false;
            self.last_state = Some(now);
            self.emitter.state(&self.state_snapshot());
        }
        let active = !self.voices.is_empty()
            || self.tracks.values().any(|t| matches!(t.phase, Phase::Starting { .. } | Phase::Playing { .. }));
        if (active && since(now, self.last_transport) >= TRANSPORT_EVERY) || (!active && self.was_active) {
            self.last_transport = Some(now);
            self.emitter.transport(&self.transport_snapshot());
        }
        self.was_active = active;
    }

    // ---- inputs owned by other parts of the app ----

    pub fn set_midi_devices(&mut self, devices: Vec<MidiDeviceView>) {
        self.midi_devices = devices;
        self.dirty = true;
    }

    pub fn set_port_status(&mut self, http: PortStatus, timer_socket: PortStatus) {
        self.http = http;
        self.timer_socket = timer_socket;
        self.dirty = true;
    }

    pub fn set_local_ip(&mut self, ip: Option<String>) {
        self.local_ip = ip;
        self.dirty = true;
    }

    pub fn set_log_path(&mut self, path: String) {
        self.log_path = path;
        self.dirty = true;
    }

    pub fn set_learning(&mut self, on: bool) {
        self.learning = on;
        self.dirty = true;
    }

    pub fn set_startup_error(&mut self, error: Option<String>) {
        self.startup_error = error;
        self.dirty = true;
    }

    // ---- snapshots ----

    fn pad_view(&self, pad: &Pad) -> PadView {
        let (position, duration) =
            pad.path.as_ref().and_then(|p| self.tracks.get(p)).map_or((0.0, 0.0), |t| (t.position, t.duration));
        PadView {
            name: pad.name.clone(),
            path: pad.path.clone(),
            color: pad.color,
            is_looping: pad.is_looping,
            keyboard_shortcut: pad.keyboard_shortcut.clone(),
            midi_note: pad.midi_note,
            volume: pad.volume,
            is_background: pad.is_background,
            fader_id: pad.fader_id.clone(),
            device_name: pad.device_name.clone(),
            output_channels: pad.output_channels.clone(),
            filter_type: pad.filter_type,
            filter_frequency: pad.filter_frequency,
            state: self.state_of(pad),
            position_seconds: position,
            duration_seconds: duration,
        }
    }

    fn engine_view(&self) -> EngineView {
        let (status, message) = if self.engine_dead {
            (EngineStatus::Error, Some("Audio engine stopped".to_string()))
        } else if let Some(m) = &self.engine_error {
            (EngineStatus::Error, Some(m.clone()))
        } else if self.devices.is_empty() {
            (EngineStatus::Starting, None)
        } else {
            (EngineStatus::Ready, None)
        };
        let device_name = self.settings.selected_audio_device_name.clone().or_else(|| {
            self.devices.iter().find(|d| d.is_default).map(|d| d.name.clone())
        });
        // ponytail: the engine does not expose its device sample rate yet.
        EngineView { status, message, sample_rate: None, device_name }
    }

    pub fn state_snapshot(&self) -> StateSnapshot {
        let s = &self.settings;
        let selected = s.selected_audio_device_name.as_deref();
        StateSnapshot {
            banks: self
                .groups
                .iter()
                .map(|g| BankView {
                    id: g.id.clone(),
                    name: g.name.clone(),
                    pads: g.pads.iter().map(|p| self.pad_view(p)).collect(),
                })
                .collect(),
            active_bank: self.active,
            faders: self
                .faders
                .iter()
                .map(|f| FaderView { id: f.id.clone(), name: f.name.clone(), volume: f.volume, midi_cc: f.midi_cc })
                .collect(),
            settings: SettingsView {
                selected_audio_device_name: s.selected_audio_device_name.clone(),
                remote_endpoint_url: s.remote_endpoint_url.clone(),
                webhook_interval_ms: s.webhook_interval_ms,
                grid_columns: s.grid_columns,
                theme_mode: s.theme_mode,
                midi_device_name: s.midi_device_name.clone(),
                buffer_frames: self.buffer_frames,
            },
            master_volume: self.master_volume,
            audio_devices: self
                .devices
                .iter()
                .map(|d| AudioDeviceView {
                    id: d.id,
                    name: d.name.clone(),
                    channels: d.channels,
                    is_default: d.is_default,
                    is_selected: selected.map_or(d.is_default, |n| n == d.name),
                })
                .collect(),
            midi_devices: self.midi_devices.clone(),
            engine: self.engine_view(),
            http: self.http.clone(),
            timer_socket: self.timer_socket.clone(),
            local_ip: self.local_ip.clone(),
            log_path: self.log_path.clone(),
            learning: self.learning,
            startup_error: self.startup_error.clone(),
        }
    }

    /// Pad states of the active bank and the master timer, from the latest engine snapshot.
    pub fn transport_snapshot(&self) -> TransportSnapshot {
        let timer_voices: Vec<TimerVoice> = self
            .voices
            .iter()
            .filter(|v| !self.tracks.get(&v.path).is_some_and(|t| t.background))
            .map(|v| TimerVoice { duration_s: v.duration_s, position_s: v.position_s, looping: v.looping, background: false })
            .collect();
        let remaining = timer::remaining_seconds(&timer_voices);
        // Never blink at idle: urgency only means something while a timed voice plays.
        let urgency = match (timer_voices.is_empty(), timer::urgency(remaining)) {
            (true, _) | (false, Urgency::Normal) => "normal",
            (false, Urgency::Warn) => "warn",
            (false, Urgency::Critical) => "critical",
            (false, Urgency::Blink) => "blink",
        };
        TransportSnapshot {
            pads: self.groups[self.active]
                .pads
                .iter()
                .map(|p| {
                    let v = self.pad_view(p);
                    TransportPad { state: v.state, position_seconds: v.position_seconds, duration_seconds: v.duration_seconds }
                })
                .collect(),
            remaining_seconds: remaining,
            formatted_remaining: timer::format_mmss(remaining),
            urgency,
            active_voices: self.voices.len(),
        }
    }
}
