//! App settings from the UI (`set_setting`), the buffer size, and swapping in a new engine.

use super::*;
use crate::api::webhook::valid_webhook_url;
use crate::audio::cpal_sink;
use crate::model::ThemeMode;

const GRID_COLUMNS: [u8; 5] = [4, 5, 6, 8, 10];
const BUFFER_FRAMES: [u32; 5] = [64, 128, 256, 512, 1024];
const BUFFER_KEY: &str = "bufferFrames";
const MIN_WEBHOOK_MS: u64 = 100;
const RESTART_TO_APPLY: &str = "Buffer size saved. Restart engine to apply";

/// The stored buffer size when it is one of the choices, else the engine default.
pub fn stored_buffer_frames(storage: &Storage) -> u32 {
    storage
        .get_setting(BUFFER_KEY)
        .ok()
        .flatten()
        .and_then(|v| v.parse().ok())
        .filter(|v| BUFFER_FRAMES.contains(v))
        .unwrap_or(EngineSettings::default().buffer_frames)
}

const HOST_KEY: &str = "audioHost";

/// The stored audio host: "default" or a host name.
pub fn stored_audio_host(storage: &Storage) -> String {
    storage.get_setting(HOST_KEY).ok().flatten().filter(|v| !v.is_empty()).unwrap_or_else(|| "default".into())
}

/// Selects the stored audio host process-wide. Call before the first engine starts.
pub fn apply_stored_audio_host(storage: &Storage) {
    cpal_sink::select_host(&stored_audio_host(storage));
}

/// Only `true` and `false`.
fn strict_bool(v: &str) -> CtlResult<bool> {
    v.parse().map_err(|_| CtlError::InvalidValue)
}

impl Controller {
    /// Keys and values as the UI sends them (strings). `gridColumns` snaps down to a choice
    /// (4, 5, 6, 8, 10); `bufferFrames` is saved and applies on the next engine restart.
    pub fn set_setting(&mut self, key: &str, value: &str) -> CtlResult {
        let value = value.trim();
        if let Some(r) = self.set_deck_setting(key, value) {
            return r;
        }
        if let Some(r) = self.set_broadcast_setting(key, value) {
            return r;
        }
        if let Some(r) = self.set_output_setting(key, value) {
            return r;
        }
        let s = &mut self.settings;
        match key {
            "themeMode" => {
                s.theme_mode = match value {
                    "system" => ThemeMode::System,
                    "light" => ThemeMode::Light,
                    "dark" => ThemeMode::Dark,
                    _ => return Err(CtlError::InvalidValue),
                }
            }
            "gridColumns" => {
                let n: i64 = value.parse().map_err(|_| CtlError::InvalidValue)?;
                s.grid_columns = GRID_COLUMNS.iter().copied().filter(|c| i64::from(*c) <= n).last().unwrap_or(GRID_COLUMNS[0]);
            }
            "remoteEndpointUrl" => {
                if !value.is_empty() && !valid_webhook_url(value) {
                    return Err(CtlError::InvalidValue);
                }
                s.remote_endpoint_url = value.to_string();
            }
            "webhookIntervalMs" => {
                let ms: u64 = value.parse().map_err(|_| CtlError::InvalidValue)?;
                s.webhook_interval_ms = ms.max(MIN_WEBHOOK_MS);
            }
            "padRemaining" => s.pad_remaining = strict_bool(value)?,
            "globalHotkeys" => s.global_hotkeys = strict_bool(value)?,
            BUFFER_KEY => {
                let frames: u32 = value.parse().ok().filter(|v| BUFFER_FRAMES.contains(v)).ok_or(CtlError::InvalidValue)?;
                self.saved("settings", self.storage.set_setting(BUFFER_KEY, &frames.to_string()));
                if frames != self.buffer_frames {
                    self.buffer_frames = frames;
                    self.emitter.notice(RESTART_TO_APPLY);
                }
                self.dirty = true;
                return Ok(());
            }
            HOST_KEY => {
                if value.is_empty() || value.len() > 64 {
                    return Err(CtlError::InvalidValue);
                }
                self.saved("settings", self.storage.set_setting(HOST_KEY, value));
                if value != self.audio_host {
                    self.audio_host = value.to_string();
                    cpal_sink::select_host(value);
                    // Device names are per host: the old choice means nothing on the new one.
                    self.settings.selected_audio_device_name = None;
                    self.saved("settings", self.storage.save_settings(&self.settings));
                    self.forget_outputs();
                }
                self.dirty = true;
                return Ok(());
            }
            _ => return Err(CtlError::UnknownSetting(key.to_string())),
        }
        self.saved("settings", self.storage.save_settings(&self.settings));
        self.dirty = true;
        Ok(())
    }

    /// What the webhook posts to: (`remoteEndpointUrl`, `webhookIntervalMs`).
    pub fn webhook_target(&self) -> (String, u64) {
        (self.settings.remote_endpoint_url.clone(), self.settings.webhook_interval_ms)
    }

    /// The buffer size the next engine starts with.
    pub fn buffer_frames(&self) -> u32 {
        self.buffer_frames
    }

    /// The sample rate the next engine starts with (None: auto).
    pub fn sample_rate(&self) -> Option<u32> {
        self.outputs.sample_rate
    }

    /// Master levels from the latest engine snapshot (refreshed by `tick`).
    pub fn levels(&self) -> LevelsSnapshot {
        self.levels
    }

    /// Opens the stored global device (None: the system default). The engine retries a missing
    /// device and falls back to the default with 2 channels until it shows up.
    pub fn apply_stored_device(&mut self) {
        self.engine.select_device(self.settings.selected_audio_device_name.clone());
    }

    /// Restart engine: stops everything, swaps in `engine` and reopens the stored device.
    /// Returns the old handle; drop it OUTSIDE the controller lock (closing streams can block).
    pub fn replace_engine(&mut self, engine: EngineHandle) -> EngineHandle {
        self.stop_all();
        let old = std::mem::replace(&mut self.engine, engine);
        self.events = self.engine.events();
        self.forget_outstanding();
        self.engine_dead = false;
        self.engine_error = None;
        self.voices.clear();
        self.levels = LevelsSnapshot::default();
        self.engine.set_master_volume(gain(self.master_volume));
        self.apply_broadcast_to_engine();
        self.apply_outputs();
        self.apply_stored_device();
        self.dirty = true;
        old
    }
}
