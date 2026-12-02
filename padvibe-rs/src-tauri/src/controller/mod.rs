//! The single source of truth for app semantics. The UI, keyboard, MIDI and HTTP all call these
//! methods; the app keeps one `Controller` behind `Arc<Mutex<_>>` and calls `tick` every ~10 ms.
//! Nothing here blocks: engine calls are channel sends and events are drained in `tick`.
//!
//! Playback state is keyed by file path (two pads with one path share it). A pad is `Starting`
//! from its trigger until the engine confirms (`VoiceStarted`) or refuses (`PlayFailed`); only
//! `handle_engine_event` turns a start into `Playing` or a finish into `Stopped`/a paused cursor.

use std::collections::{HashMap, HashSet};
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
use crate::storage::library::Library;
use crate::storage::{Storage, StorageError};
use crate::timer::{self, TimerVoice, Urgency};

pub use crate::snapshot::PadState;
pub use midi::LearnTarget;

mod banks;
mod broadcast;
mod decks;
mod devices;
mod faders;
mod library;
mod midi;
mod outputs;
mod pads;
mod playback;
mod record;
mod settings;

pub use broadcast::{BroadcastView, InputArg, InputDeviceView, InputView, Keychain, LogEntry, MemorySecrets, SecretStore, StereoLevel, StreamProfileView};
pub use decks::{deck_gain, DeckLevel, DeckView, DecksView};
pub use library::is_supported_audio;
pub use outputs::stored_sample_rate;
pub use record::RecordView;
pub use settings::{apply_stored_audio_host, stored_buffer_frames};

/// A start the engine has not confirmed by then is cancelled.
const STARTING_EXPIRY: Duration = Duration::from_secs(2);
/// Extra time a start gets while the engine decodes its file (`Decoding`); only a decode stuck
/// this long is cancelled as slow.
const DECODE_GRACE: Duration = Duration::from_secs(30);
/// Plays are ignored this long after a tab switch.
const SWITCH_GUARD: Duration = Duration::from_millis(100);
/// At most one volume save per pad in this window (MIDI sends ~100 changes a second).
const VOLUME_SAVE_EVERY: Duration = Duration::from_millis(250);
/// `state` at most 30 times a second, `transport` 20 times a second while anything plays.
const STATE_EVERY: Duration = Duration::from_nanos(1_000_000_000 / 30);
const TRANSPORT_EVERY: Duration = Duration::from_millis(50);
const SLOW_DEVICE: &str = "Audio device is slow to respond";

/// `Display` is the message the UI shows verbatim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CtlError {
    /// A pad, bank or fader index (or fader id) that does not exist.
    InvalidIndex,
    /// A non-finite or out-of-range number.
    InvalidValue,
    /// The file name of a file that is not mp3, wav, ogg or flac.
    UnsupportedFile(String),
    /// The file name of a source file that does not exist.
    MissingFile(String),
    ShortcutTaken { key: String, pad: String },
    /// MIDI Learn without a connected MIDI device.
    NoMidiDevice,
    LastPad,
    LastBank,
    /// A pad, bank or fader name that is empty after trimming.
    EmptyName,
    /// `set_setting` with a key it does not know.
    UnknownSetting(String),
    /// A file for a `stopAll` pad.
    StopAllPad,
    /// A trim outside the file, or an end less than 50 ms after the start.
    InvalidTrim,
    /// A load onto a playing deck (1-based deck number).
    DeckPlaying(usize),
    /// A broadcast failure (stream config, keychain, connection), shown verbatim.
    Broadcast(String),
}

impl std::fmt::Display for CtlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CtlError::InvalidIndex => f.write_str("Invalid index"),
            CtlError::InvalidValue => f.write_str("Invalid value"),
            CtlError::UnsupportedFile(name) => write!(f, "Unsupported file type: {name}"),
            CtlError::MissingFile(name) => write!(f, "File not found: {name}"),
            CtlError::ShortcutTaken { key, pad } => write!(f, "Key {key} is already used by {pad}"),
            CtlError::NoMidiDevice => f.write_str("Connect a MIDI device in Settings → MIDI first"),
            CtlError::LastPad => f.write_str("A bank keeps at least one pad"),
            CtlError::LastBank => f.write_str("The last bank cannot be deleted"),
            CtlError::EmptyName => f.write_str("Name cannot be empty"),
            CtlError::UnknownSetting(key) => write!(f, "Unknown setting: {key}"),
            CtlError::StopAllPad => f.write_str("A Stop all pad cannot hold a file. Make it a sample pad first"),
            CtlError::InvalidTrim => {
                f.write_str("Trim must start at 0 s or later and end at least 50 ms after the start, within the file")
            }
            CtlError::DeckPlaying(n) => write!(f, "Deck {n} is playing: pause it first"),
            CtlError::Broadcast(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for CtlError {}

pub type CtlResult<T = ()> = Result<T, CtlError>;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Phase {
    #[default]
    Stopped,
    /// `since`: when the 2 s confirmation window opened (pushed on by `Decoding`).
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
    /// Active-bank index of the pad that last started it (follow-next starts the pad after it).
    pad: usize,
    /// The last start played to the end of the file (no trim end), so `duration` is the file length.
    open_end: bool,
    /// The file length, once a start without a trim end has reported it.
    file_duration: Option<f64>,
}

/// Throttle bookkeeping for one pad's volume saves.
#[derive(Default)]
struct VolumeSave {
    last: Option<Instant>,
    pending: bool,
}

impl VolumeSave {
    /// True when the value should be saved now; otherwise it is marked pending.
    fn hit(&mut self, now: Instant) -> bool {
        self.pending = true;
        self.due(now, false)
    }

    /// True (and no longer pending) when a pending save is due, or whenever pending if `force`.
    fn due(&mut self, now: Instant, force: bool) -> bool {
        if self.pending && (force || since(now, self.last) >= VOLUME_SAVE_EVERY) {
            self.pending = false;
            self.last = Some(now);
            return true;
        }
        false
    }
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

/// Moves (or with `None`, drops) every `(bank, pad)` key after a pad or bank was removed.
fn reindex<V>(map: &mut HashMap<(usize, usize), V>, f: impl Fn(usize, usize) -> Option<(usize, usize)>) {
    *map = std::mem::take(map).into_iter().filter_map(|((b, p), v)| f(b, p).map(|k| (k, v))).collect();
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
    audio_host: String,
    outputs: outputs::Outputs,
    record: record::Record,
    /// Master levels of the latest engine snapshot.
    levels: LevelsSnapshot,

    tracks: HashMap<String, Track>,
    /// Voices of the latest engine snapshot.
    voices: Vec<VoiceInfo>,
    devices: Vec<DeviceInfo>,
    engine_dead: bool,
    engine_error: Option<String>,
    /// Rate of the most recently opened output device, for Diagnostics.
    output_rate: Option<u32>,
    switch_guard_until: Option<Instant>,
    /// Keyed by (bank, pad) index: `reindex` keeps them right when pads or banks are removed.
    volume_saves: HashMap<(usize, usize), VolumeSave>,
    fader_saves: HashMap<String, VolumeSave>,
    library: Option<Library>,
    /// Outside path -> its library copy, so sanitize copies a file in once per run of the app.
    imported: HashMap<String, String>,
    /// A global device choice waiting out its debounce.
    pending_device: Option<(Option<String>, Instant)>,
    /// Per-pad device choices waiting out their debounce, keyed like `volume_saves`.
    pending_outputs: HashMap<(usize, usize), (Option<String>, Instant)>,
    upgrade_notice_sent: bool,
    /// The last first-stage panic stop (a second one within 2 s hard-stops).
    panic_at: Option<Instant>,
    /// Pads a follow-next chain started since the last user trigger (loop guard).
    follow_visited: HashSet<usize>,

    midi_devices: Vec<MidiDeviceView>,
    http: PortStatus,
    timer_socket: PortStatus,
    local_ip: Option<String>,
    log_path: String,
    learn: Option<midi::Learn>,
    midi: Option<midi::MidiLink>,
    startup_error: Option<String>,

    dirty: bool,
    last_state: Option<Instant>,
    last_transport: Option<Instant>,
    decks: decks::Decks,
    broadcast: broadcast::Broadcast,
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
        let buffer_frames = settings::stored_buffer_frames(&storage);
        let audio_host = settings::stored_audio_host(&storage);
        let outputs = outputs::Outputs::load(&storage);
        let record = record::Record::load(&storage);
        let decks = decks::Decks::load(&storage)?;
        let broadcast = broadcast::Broadcast::load(&storage, clock.clone())?;
        let mut ctl = Controller {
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
            buffer_frames,
            audio_host,
            outputs,
            record,
            levels: LevelsSnapshot::default(),
            tracks: HashMap::new(),
            voices: Vec::new(),
            devices: Vec::new(),
            engine_dead: false,
            engine_error: None,
            output_rate: None,
            switch_guard_until: None,
            volume_saves: HashMap::new(),
            fader_saves: HashMap::new(),
            library: None,
            imported: HashMap::new(),
            pending_device: None,
            pending_outputs: HashMap::new(),
            upgrade_notice_sent: false,
            panic_at: None,
            follow_visited: HashSet::new(),
            midi_devices: Vec::new(),
            http: PortStatus::Running,
            timer_socket: PortStatus::Running,
            local_ip: None,
            log_path: String::new(),
            learn: None,
            midi: None,
            startup_error: None,
            dirty: true,
            last_state: None,
            last_transport: None,
            was_active: false,
            decks,
            broadcast,
        };
        ctl.apply_broadcast_to_engine();
        ctl.apply_outputs();
        Ok(ctl)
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

    pub fn set_startup_error(&mut self, error: Option<String>) {
        self.startup_error = error;
        self.dirty = true;
    }

    // ---- snapshots ----

    /// Position and duration are relative to the trim region (engine times are absolute).
    fn pad_view(&self, pad: &Pad) -> PadView {
        let (position, duration) = pad.path.as_ref().and_then(|p| self.tracks.get(p)).map_or((0.0, 0.0), |t| {
            ((t.position - pad.trim_start).max(0.0), (t.duration - pad.trim_start).max(0.0))
        });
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
            play_mode: pad.play_mode,
            fade_in_ms: pad.fade_in_ms,
            fade_out_ms: pad.fade_out_ms,
            choke_group: pad.choke_group,
            kind: pad.kind,
            trim_start: pad.trim_start,
            trim_end: pad.trim_end,
            follow_next: pad.follow_next,
            send_program: pad.send_program,
            program_volume: pad.program_volume,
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
        EngineView { status, message, sample_rate: self.output_rate, device_name }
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
                audio_host: self.audio_host.clone(),
                pad_remaining: s.pad_remaining,
                global_hotkeys: s.global_hotkeys,
                sample_rate: self.outputs.sample_rate,
                main_channels: self.outputs.main_channels,
                booth: self.outputs.booth.clone(),
                deck_outputs: self.outputs.decks.to_vec(),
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
            audio_hosts: crate::audio::cpal_sink::available_host_names(),
            midi_devices: self.midi_devices.clone(),
            engine: self.engine_view(),
            http: self.http.clone(),
            timer_socket: self.timer_socket.clone(),
            local_ip: self.local_ip.clone(),
            log_path: self.log_path.clone(),
            learning: self.learn.is_some(),
            startup_error: self.startup_error.clone(),
            decks: self.decks_view(),
            broadcast: self.broadcast_view(),
        }
    }

    /// Pad states of the active bank and the master timer, from the latest engine snapshot.
    pub fn transport_snapshot(&self) -> TransportSnapshot {
        let timer_voices: Vec<TimerVoice> = self
            .voices
            .iter()
            .filter(|v| !self.tracks.get(&v.path).is_some_and(|t| t.background) && !self.is_deck_voice(v.voice))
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
