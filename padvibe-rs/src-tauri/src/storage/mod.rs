mod migrate;

use crate::model::{Fader, FilterType, Pad, PadGroup, Settings, ThemeMode};
use rusqlite::types::FromSql;
use rusqlite::{Connection, Row};
use std::collections::HashMap;
use std::fmt;
use std::path::Path;

pub const DB_FILE: &str = "padvibe.db";
pub const SCHEMA_VERSION: i32 = 2;

#[derive(Debug)]
pub enum StorageError {
    /// The file was written by a newer PadVibe; it is left untouched.
    NewerVersion(i32),
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NewerVersion(v) => {
                write!(f, "database version {v} is newer than this app supports ({SCHEMA_VERSION})")
            }
            Self::Sqlite(e) => write!(f, "database error: {e}"),
            Self::Io(e) => write!(f, "file error: {e}"),
        }
    }
}

impl std::error::Error for StorageError {}

impl From<rusqlite::Error> for StorageError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sqlite(e)
    }
}

impl From<std::io::Error> for StorageError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, StorageError>;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct OpenReport {
    pub migrated_from: Option<i32>,
    /// Pads whose per-pad output device was cleared by the migration.
    pub reset_pad_devices: usize,
}

pub struct Storage {
    conn: Connection,
}

impl Storage {
    /// Opens (creating or migrating as needed) `<dir>/padvibe.db`.
    pub fn open(dir: &Path) -> Result<(Storage, OpenReport)> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(DB_FILE);
        let mut conn = Connection::open(&path)?;
        let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(StorageError::NewerVersion(version));
        }
        conn.pragma_update(None, "foreign_keys", true)?;

        let mut report = OpenReport::default();
        if version < SCHEMA_VERSION {
            if migrate::has_v1_tables(&conn)? {
                std::fs::copy(&path, dir.join("padvibe.db.v1.bak"))?;
                report.reset_pad_devices = migrate::v1_to_v2(&mut conn)?;
                report.migrated_from = Some(1);
            } else {
                migrate::create_v2(&mut conn)?;
            }
        }
        if let Err(e) = migrate::import_legacy_json(&mut conn, dir) {
            tracing::warn!("pads.json import failed: {e}");
        }
        Ok((Storage { conn }, report))
    }

    pub fn load_groups(&self) -> Result<Vec<PadGroup>> {
        let mut groups_q = self.conn.prepare("SELECT id, name FROM pad_groups ORDER BY position, rowid")?;
        let mut pads_q = self.conn.prepare("SELECT * FROM pads WHERE group_id = ? ORDER BY idx")?;
        let heads = groups_q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default())))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut groups = Vec::with_capacity(heads.len());
        for (id, name) in heads {
            let pads = pads_q.query_map([&id], |r| Ok(pad_from_row(r)))?.collect::<rusqlite::Result<_>>()?;
            groups.push(PadGroup { id, name, pads });
        }
        Ok(groups)
    }

    pub fn load_faders(&self) -> Result<Vec<Fader>> {
        let mut q = self.conn.prepare("SELECT * FROM faders ORDER BY rowid")?;
        let faders = q
            .query_map([], |r| {
                Ok(Fader {
                    id: r.get("id")?,
                    name: col(r, "name").unwrap_or_default(),
                    volume: col(r, "volume").unwrap_or(1.0),
                    midi_cc: col(r, "midi_cc"),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(faders)
    }

    pub fn load_settings(&self) -> Result<Settings> {
        let mut q = self.conn.prepare("SELECT key, value FROM settings")?;
        let map: HashMap<String, String> = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, col::<String>(r, "value"))))?
            .filter_map(|row| match row {
                Ok((k, Some(v))) => Some(Ok((k, v))),
                Ok(_) => None,
                Err(e) => Some(Err(e)),
            })
            .collect::<rusqlite::Result<_>>()?;
        let d = Settings::default();
        Ok(Settings {
            selected_audio_device_id: map.get("selectedAudioDeviceId").and_then(|v| v.parse().ok()),
            selected_audio_device_name: map.get("selectedAudioDeviceName").cloned(),
            remote_endpoint_url: map.get("remoteEndpointUrl").cloned().unwrap_or(d.remote_endpoint_url),
            webhook_interval_ms: map.get("webhookIntervalMs").and_then(|v| v.parse().ok()).unwrap_or(d.webhook_interval_ms),
            grid_columns: map.get("gridColumns").and_then(|v| v.parse().ok()).unwrap_or(d.grid_columns),
            theme_mode: map.get("themeMode").map_or(ThemeMode::System, |v| ThemeMode::from_db(v)),
            midi_device_name: map.get("midiDeviceName").cloned(),
        })
    }
}

/// Column value, or None for NULL and for a value of the wrong type (bad data never errors).
fn col<T: FromSql>(row: &Row, name: &str) -> Option<T> {
    row.get::<_, Option<T>>(name).ok().flatten()
}

fn pad_from_row(r: &Row) -> Pad {
    let d = Pad::default();
    Pad {
        name: col(r, "name").unwrap_or(d.name),
        path: col(r, "path"),
        color: col(r, "color").or(d.color),
        is_looping: col::<i64>(r, "is_looping") == Some(1),
        keyboard_shortcut: col(r, "keyboard_shortcut"),
        midi_note: col(r, "midi_note"),
        volume: col(r, "volume").unwrap_or(d.volume),
        is_background: col::<i64>(r, "is_background") == Some(1),
        fader_id: col(r, "fader_id"),
        device_id: col(r, "device_id"),
        device_name: col(r, "device_name"),
        output_channels: col::<String>(r, "output_channels").and_then(|s| serde_json::from_str(&s).ok()),
        filter_type: col::<String>(r, "filter_type").map_or(FilterType::None, |s| FilterType::from_db(&s)),
        filter_frequency: col(r, "filter_frequency").unwrap_or(d.filter_frequency),
    }
}
