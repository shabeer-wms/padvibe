use serde::{Deserialize, Serialize};

pub const DEFAULT_PAD_COLOR: i64 = 0xFFB0BEC5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FilterType {
    #[default]
    None,
    LowPass,
    HighPass,
}

impl FilterType {
    /// Unknown strings fall back to `None`.
    pub fn from_db(s: &str) -> Self {
        match s {
            "lowpass" => Self::LowPass,
            "highpass" => Self::HighPass,
            _ => Self::None,
        }
    }

    pub fn as_db(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::LowPass => "lowpass",
            Self::HighPass => "highpass",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayMode {
    #[default]
    Toggle,
    Restart,
    Stop,
    Ignore,
    Hold,
}

impl PlayMode {
    /// Unknown strings fall back to `Toggle`.
    pub fn from_db(s: &str) -> Self {
        match s {
            "restart" => Self::Restart,
            "stop" => Self::Stop,
            "ignore" => Self::Ignore,
            "hold" => Self::Hold,
            _ => Self::Toggle,
        }
    }

    pub fn as_db(self) -> &'static str {
        match self {
            Self::Toggle => "toggle",
            Self::Restart => "restart",
            Self::Stop => "stop",
            Self::Ignore => "ignore",
            Self::Hold => "hold",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PadKind {
    #[default]
    #[serde(rename = "sample")]
    Sample,
    #[serde(rename = "stopAll")]
    StopAll,
}

impl PadKind {
    /// Unknown strings fall back to `Sample`.
    pub fn from_db(s: &str) -> Self {
        if s == "stopAll" { Self::StopAll } else { Self::Sample }
    }

    pub fn as_db(self) -> &'static str {
        match self {
            Self::Sample => "sample",
            Self::StopAll => "stopAll",
        }
    }
}

pub const MAX_FADE_MS: u32 = 10_000;

/// How `move_pad` treats the target pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PadMoveMode {
    /// Into an empty pad (no file, default `Pad <n>` name); into an occupied one it swaps.
    Move,
    Swap,
    /// Duplicates the pad (sharing its library file) without its shortcut and MIDI trigger.
    Copy,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Pad {
    pub name: String,
    pub path: Option<String>,
    pub color: Option<i64>,
    pub is_looping: bool,
    pub keyboard_shortcut: Option<String>,
    pub midi_note: Option<i64>,
    pub volume: f64,
    pub is_background: bool,
    pub fader_id: Option<String>,
    pub device_id: Option<i64>,
    pub device_name: Option<String>,
    pub output_channels: Option<Vec<u32>>,
    pub filter_type: FilterType,
    pub filter_frequency: f64,
    pub play_mode: PlayMode,
    pub fade_in_ms: u32,
    pub fade_out_ms: u32,
    /// 1..=8
    pub choke_group: Option<u8>,
    pub kind: PadKind,
    /// Seconds, >= 0.
    pub trim_start: f64,
    /// Seconds; always > `trim_start` when set.
    pub trim_end: Option<f64>,
    pub follow_next: bool,
    /// Also sent to the Program (on-air) bus.
    pub send_program: bool,
    /// Program send fader position, 0..=1.
    pub program_volume: f64,
}

impl Default for Pad {
    fn default() -> Self {
        Pad {
            name: "Pad".into(),
            path: None,
            color: Some(DEFAULT_PAD_COLOR),
            is_looping: false,
            keyboard_shortcut: None,
            midi_note: None,
            volume: 1.0,
            is_background: false,
            fader_id: None,
            device_id: None,
            device_name: None,
            output_channels: None,
            filter_type: FilterType::None,
            filter_frequency: 20000.0,
            play_mode: PlayMode::Toggle,
            fade_in_ms: 0,
            fade_out_ms: 0,
            choke_group: None,
            kind: PadKind::Sample,
            trim_start: 0.0,
            trim_end: None,
            follow_next: false,
            send_program: false,
            program_volume: 1.0,
        }
    }
}

impl Pad {
    /// Puts the pad-feature fields in range (fades 0..=10000, choke 1..=8, trim_start >= 0,
    /// trim_end > trim_start). Used on load and by the setters.
    pub fn normalize_features(&mut self) {
        self.fade_in_ms = self.fade_in_ms.min(MAX_FADE_MS);
        self.fade_out_ms = self.fade_out_ms.min(MAX_FADE_MS);
        self.choke_group = self.choke_group.filter(|g| (1..=8).contains(g));
        if !(self.trim_start.is_finite() && self.trim_start > 0.0) {
            self.trim_start = 0.0;
        }
        self.trim_end = self.trim_end.filter(|e| e.is_finite() && *e > self.trim_start);
    }

    /// The `n`th pad of a new group (`Pad n`).
    pub fn empty(n: usize) -> Pad {
        Pad { name: format!("Pad {n}"), ..Pad::default() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PadGroup {
    pub id: String,
    pub name: String,
    pub pads: Vec<Pad>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fader {
    pub id: String,
    pub name: String,
    pub volume: f64,
    pub midi_cc: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    /// The `ThemeMode.dark` strings Flutter stored; anything unknown is `System`.
    pub fn from_db(s: &str) -> Self {
        match s {
            "ThemeMode.light" => Self::Light,
            "ThemeMode.dark" => Self::Dark,
            _ => Self::System,
        }
    }

    pub fn as_db(self) -> &'static str {
        match self {
            Self::System => "ThemeMode.system",
            Self::Light => "ThemeMode.light",
            Self::Dark => "ThemeMode.dark",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub selected_audio_device_id: Option<i64>,
    pub selected_audio_device_name: Option<String>,
    pub remote_endpoint_url: String,
    pub webhook_interval_ms: u64,
    pub grid_columns: u8,
    pub theme_mode: ThemeMode,
    pub midi_device_name: Option<String>,
    pub pad_remaining: bool,
    pub global_hotkeys: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            selected_audio_device_id: None,
            selected_audio_device_name: None,
            remote_endpoint_url: String::new(),
            webhook_interval_ms: 1000,
            grid_columns: 5,
            theme_mode: ThemeMode::System,
            midi_device_name: None,
            pad_remaining: true,
            global_hotkeys: false,
        }
    }
}
