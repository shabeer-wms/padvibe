pub mod library;
mod migrate;

use crate::model::{Fader, FilterType, Pad, PadGroup, Settings, ThemeMode};
use rusqlite::types::FromSql;
use rusqlite::{params, Connection, Row, Transaction};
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

    /// Upserts the group row and all its pads in one transaction; pads past the end are removed.
    pub fn save_group(&self, group: &PadGroup, position: usize) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO pad_groups (id, name, position) VALUES (?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, position = excluded.position",
            params![group.id, group.name, position as i64],
        )?;
        for (idx, pad) in group.pads.iter().enumerate() {
            upsert_pad(&tx, &group.id, idx, pad)?;
        }
        tx.execute("DELETE FROM pads WHERE group_id = ? AND idx >= ?", params![group.id, group.pads.len() as i64])?;
        Ok(tx.commit()?)
    }

    /// Updates only the row keyed by `(group_id, idx)`, inserting it if absent.
    pub fn save_pad(&self, group_id: &str, idx: usize, pad: &Pad) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        upsert_pad(&tx, group_id, idx, pad)?;
        Ok(tx.commit()?)
    }

    /// Pads go with the group through the foreign key cascade.
    pub fn delete_group(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM pad_groups WHERE id = ?", [id])?;
        Ok(())
    }

    pub fn save_fader(&self, f: &Fader) -> Result<()> {
        self.conn.execute(
            "INSERT INTO faders (id, name, volume, midi_cc) VALUES (?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, volume = excluded.volume, midi_cc = excluded.midi_cc",
            params![f.id, f.name, f.volume, f.midi_cc],
        )?;
        Ok(())
    }

    /// Unlinks the fader's pads (they keep their volume) and removes it, atomically.
    pub fn delete_fader(&self, id: &str) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("UPDATE pads SET fader_id = NULL WHERE fader_id = ?", [id])?;
        tx.execute("DELETE FROM faders WHERE id = ?", [id])?;
        Ok(tx.commit()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        upsert_setting(&self.conn, key, value)
    }

    /// Writes every key in the string formats Flutter used, so a downgrade still reads them.
    /// Unset optional values remove their key.
    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let optional = [
            ("selectedAudioDeviceId", s.selected_audio_device_id.map(|v| v.to_string())),
            ("selectedAudioDeviceName", s.selected_audio_device_name.clone()),
            ("midiDeviceName", s.midi_device_name.clone()),
        ];
        for (key, value) in optional {
            match value {
                Some(v) => upsert_setting(&tx, key, &v)?,
                None => {
                    tx.execute("DELETE FROM settings WHERE key = ?", [key])?;
                }
            }
        }
        upsert_setting(&tx, "remoteEndpointUrl", &s.remote_endpoint_url)?;
        upsert_setting(&tx, "webhookIntervalMs", &s.webhook_interval_ms.to_string())?;
        upsert_setting(&tx, "gridColumns", &s.grid_columns.to_string())?;
        upsert_setting(&tx, "themeMode", s.theme_mode.as_db())?;
        Ok(tx.commit()?)
    }

    /// Makes every later write on this connection fail (SQLITE_READONLY); for tests.
    #[doc(hidden)]
    pub fn force_query_only(&self) -> Result<()> {
        Ok(self.conn.pragma_update(None, "query_only", true)?)
    }
}

fn upsert_setting(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

fn upsert_pad(tx: &Transaction, group_id: &str, idx: usize, p: &Pad) -> rusqlite::Result<()> {
    let channels = p.output_channels.as_ref().map(|c| serde_json::to_string(c).expect("int list serializes"));
    tx.prepare_cached(
        "INSERT INTO pads (group_id, idx, name, color, path, is_looping, keyboard_shortcut, midi_note, volume,
                           is_background, fader_id, device_id, device_name, output_channels, filter_type, filter_frequency)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(group_id, idx) DO UPDATE SET
            name = excluded.name, color = excluded.color, path = excluded.path, is_looping = excluded.is_looping,
            keyboard_shortcut = excluded.keyboard_shortcut, midi_note = excluded.midi_note, volume = excluded.volume,
            is_background = excluded.is_background, fader_id = excluded.fader_id, device_id = excluded.device_id,
            device_name = excluded.device_name, output_channels = excluded.output_channels,
            filter_type = excluded.filter_type, filter_frequency = excluded.filter_frequency",
    )?
    .execute(params![
        group_id, idx as i64, p.name, p.color, p.path, p.is_looping, p.keyboard_shortcut, p.midi_note, p.volume,
        p.is_background, p.fader_id, p.device_id, p.device_name, channels, p.filter_type.as_db(), p.filter_frequency
    ])?;
    Ok(())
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
