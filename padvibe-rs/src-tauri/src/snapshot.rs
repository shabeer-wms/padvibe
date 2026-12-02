//! What the controller pushes to the frontend. Field for field the shapes in
//! `ui/src/lib/types.ts` (authoritative); `tests/fixtures/state_snapshot.golden.json` guards the keys.

use std::sync::Mutex;

use serde::Serialize;

use crate::api::diagnostics::PortStatus;
use crate::audio::mixer::BlockLevels;
use crate::controller::{BroadcastView, DecksView, LearnTarget};
use crate::model::{FilterType, PadKind, PlayMode, ThemeMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PadState {
    Empty,
    Stopped,
    Starting,
    Playing,
    Paused,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PadView {
    pub name: String,
    pub path: Option<String>,
    pub color: Option<i64>,
    pub is_looping: bool,
    pub keyboard_shortcut: Option<String>,
    pub midi_note: Option<i64>,
    pub volume: f64,
    pub is_background: bool,
    pub fader_id: Option<String>,
    pub device_name: Option<String>,
    pub output_channels: Option<Vec<u32>>,
    pub filter_type: FilterType,
    pub filter_frequency: f64,
    pub play_mode: PlayMode,
    pub fade_in_ms: u32,
    pub fade_out_ms: u32,
    pub choke_group: Option<u8>,
    pub kind: PadKind,
    pub trim_start: f64,
    pub trim_end: Option<f64>,
    pub follow_next: bool,
    pub send_program: bool,
    pub program_volume: f64,
    pub state: PadState,
    pub position_seconds: f64,
    pub duration_seconds: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BankView {
    pub id: String,
    pub name: String,
    pub pads: Vec<PadView>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FaderView {
    pub id: String,
    pub name: String,
    pub volume: f64,
    pub midi_cc: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    pub selected_audio_device_name: Option<String>,
    pub remote_endpoint_url: String,
    pub webhook_interval_ms: u64,
    pub grid_columns: u8,
    pub theme_mode: ThemeMode,
    pub midi_device_name: Option<String>,
    pub buffer_frames: u32,
    pub pad_remaining: bool,
    pub global_hotkeys: bool,
    /// "default" or a host name from `audioHosts`.
    pub audio_host: String,
    /// None: "auto" (each device's default). `engine.sampleRate` is the actual rate.
    pub sample_rate: Option<u32>,
    /// The main output's 0-based channel pair; None: the first channels.
    pub main_channels: Option<[u32; 2]>,
    /// No device: no booth.
    pub booth: OutputView,
    /// One per possible deck (4); no device: the main output.
    pub deck_outputs: Vec<OutputView>,
}

/// An output choice: a device and a 0-based channel pair on it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct OutputView {
    pub device: Option<String>,
    pub channels: Option<[u32; 2]>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDeviceView {
    pub id: i64,
    pub name: String,
    pub channels: u16,
    pub is_default: bool,
    pub is_selected: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MidiDeviceView {
    pub name: String,
    pub connected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineStatus {
    Starting,
    Ready,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineView {
    pub status: EngineStatus,
    pub message: Option<String>,
    pub sample_rate: Option<u32>,
    pub device_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StateSnapshot {
    pub banks: Vec<BankView>,
    pub active_bank: usize,
    pub faders: Vec<FaderView>,
    pub settings: SettingsView,
    pub master_volume: f64,
    pub audio_devices: Vec<AudioDeviceView>,
    /// Audio host APIs this build offers (the UI shows a picker when there is more than one).
    pub audio_hosts: Vec<String>,
    pub midi_devices: Vec<MidiDeviceView>,
    pub engine: EngineView,
    pub http: PortStatus,
    pub timer_socket: PortStatus,
    pub local_ip: Option<String>,
    pub log_path: String,
    pub learning: bool,
    pub startup_error: Option<String>,
    pub decks: DecksView,
    pub broadcast: BroadcastView,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransportPad {
    pub state: PadState,
    pub position_seconds: f64,
    pub duration_seconds: f64,
}

/// `pads` is the active bank only, index-aligned with `banks[activeBank].pads`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransportSnapshot {
    pub pads: Vec<TransportPad>,
    pub remaining_seconds: f64,
    pub formatted_remaining: String,
    /// `normal`, `warn`, `critical` or `blink`.
    pub urgency: &'static str,
    pub active_voices: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LevelsSnapshot {
    pub peak_l: f32,
    pub peak_r: f32,
    pub rms_l: f32,
    pub rms_r: f32,
}

impl From<BlockLevels> for LevelsSnapshot {
    fn from(l: BlockLevels) -> Self {
        LevelsSnapshot { peak_l: l.peak_l, peak_r: l.peak_r, rms_l: l.rms_l, rms_r: l.rms_r }
    }
}

/// Where the controller's events go (the Tauri shell in the app). Calls must not block.
pub trait Emitter: Send + Sync {
    fn state(&self, s: &StateSnapshot);
    fn transport(&self, t: &TransportSnapshot);
    fn levels(&self, l: &LevelsSnapshot);
    fn notice(&self, message: &str);
    /// MIDI Learn assigned Trigger ID `id` to `target` (the `midi_learned` event).
    fn midi_learned(&self, _target: LearnTarget, _id: i64) {}
    /// The `deckState` event (latest value only, at most 30 Hz).
    fn decks(&self, _d: &DecksView) {}
    /// The `broadcast` event (latest value only, at most 30 Hz).
    fn broadcast(&self, _b: &BroadcastView) {}
}

/// Test double that keeps everything it is given.
#[derive(Default)]
pub struct RecordingEmitter {
    pub states: Mutex<Vec<StateSnapshot>>,
    pub transports: Mutex<Vec<TransportSnapshot>>,
    pub levels: Mutex<Vec<LevelsSnapshot>>,
    pub notices: Mutex<Vec<String>>,
    pub learned: Mutex<Vec<(LearnTarget, i64)>>,
    pub decks: Mutex<Vec<DecksView>>,
    pub broadcasts: Mutex<Vec<BroadcastView>>,
}

fn push<T>(m: &Mutex<Vec<T>>, v: T) {
    m.lock().unwrap_or_else(|e| e.into_inner()).push(v);
}

impl Emitter for RecordingEmitter {
    fn state(&self, s: &StateSnapshot) {
        push(&self.states, s.clone());
    }
    fn transport(&self, t: &TransportSnapshot) {
        push(&self.transports, t.clone());
    }
    fn levels(&self, l: &LevelsSnapshot) {
        push(&self.levels, *l);
    }
    fn notice(&self, message: &str) {
        push(&self.notices, message.to_string());
    }
    fn midi_learned(&self, target: LearnTarget, id: i64) {
        push(&self.learned, (target, id));
    }
    fn decks(&self, d: &DecksView) {
        push(&self.decks, d.clone());
    }
    fn broadcast(&self, b: &BroadcastView) {
        push(&self.broadcasts, b.clone());
    }
}
