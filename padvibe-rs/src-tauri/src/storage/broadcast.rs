//! Stream profiles and live inputs (`stream_profiles`, `inputs`). Broadcast settings
//! (`programVolume`, `duckDb`, `autoConnect`, `cueDevice`, `cueChannels`) are plain `settings` keys.
//! Stream passwords are never stored here: a profile row holds only `secret_ref`, the OS keychain
//! entry's name.

use rusqlite::{params, Connection, Row};
use serde::{Deserialize, Serialize};

use super::{col, Result, Storage};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProfileKind {
    LibretimeMain,
    LibretimeShow,
    #[default]
    Icecast,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProfileFormat {
    #[default]
    Mp3,
    Opus,
}

/// What `stream_profile_save` / `stream_profile_test` take (the UI's `StreamProfileInput`) and,
/// with `hasPassword`, the snapshot's `StreamProfileView`. `id` None creates.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamProfile {
    pub id: Option<i64>,
    pub name: String,
    pub kind: ProfileKind,
    pub host: String,
    pub port: u16,
    pub mount: String,
    pub user: String,
    pub tls: bool,
    pub format: ProfileFormat,
    pub bitrate: u32,
    pub sample_rate: u32,
    pub channels: u8,
    pub name_tag: String,
    pub description: String,
    pub genre: String,
    pub public: bool,
}

/// A stored profile: the keychain entry name rides along, never the password.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileRow {
    pub profile: StreamProfile,
    pub secret_ref: Option<String>,
}

/// A live input. `volume` is a fader position; channels are 0-based (mono or a stereo pair).
#[derive(Clone, Debug, PartialEq)]
pub struct InputRow {
    pub id: i64,
    pub device_name: String,
    pub channels: (u16, Option<u16>),
    pub name: String,
    pub volume: f64,
    pub mute: bool,
    pub to_program: bool,
    pub monitor: bool,
    pub talkover: bool,
}

/// Idempotent; runs on every open (the tables are part of the unreleased v2 schema).
pub(super) fn ensure_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS stream_profiles (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             name TEXT NOT NULL,
             kind TEXT NOT NULL,
             host TEXT NOT NULL,
             port INTEGER NOT NULL,
             mount TEXT NOT NULL,
             user TEXT NOT NULL,
             secret_ref TEXT,
             tls INTEGER NOT NULL DEFAULT 0,
             format TEXT NOT NULL,
             bitrate INTEGER NOT NULL,
             sample_rate INTEGER NOT NULL,
             channels INTEGER NOT NULL,
             name_tag TEXT NOT NULL DEFAULT '',
             description TEXT NOT NULL DEFAULT '',
             genre TEXT NOT NULL DEFAULT '',
             public INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS inputs (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             device_name TEXT NOT NULL,
             channels TEXT NOT NULL,
             name TEXT NOT NULL,
             volume REAL NOT NULL DEFAULT 1,
             mute INTEGER NOT NULL DEFAULT 0,
             to_program INTEGER NOT NULL DEFAULT 1,
             monitor INTEGER NOT NULL DEFAULT 0,
             talkover INTEGER NOT NULL DEFAULT 0
         );",
    )
}

/// Enum <-> the camelCase string the UI uses (also what is stored).
fn to_db<T: Serialize>(v: T) -> String {
    serde_json::to_value(v).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn from_db<T: for<'de> Deserialize<'de> + Default>(s: Option<String>) -> T {
    s.and_then(|s| serde_json::from_value(serde_json::Value::String(s)).ok()).unwrap_or_default()
}

fn profile_from_row(r: &Row) -> ProfileRow {
    let flag = |name: &str| col::<i64>(r, name).is_some_and(|v| v != 0);
    ProfileRow {
        profile: StreamProfile {
            id: col(r, "id"),
            name: col(r, "name").unwrap_or_default(),
            kind: from_db(col(r, "kind")),
            host: col(r, "host").unwrap_or_default(),
            port: col::<i64>(r, "port").and_then(|p| u16::try_from(p).ok()).unwrap_or(0),
            mount: col(r, "mount").unwrap_or_default(),
            user: col(r, "user").unwrap_or_default(),
            tls: flag("tls"),
            format: from_db(col(r, "format")),
            bitrate: col::<i64>(r, "bitrate").and_then(|v| u32::try_from(v).ok()).unwrap_or(128),
            sample_rate: col::<i64>(r, "sample_rate").and_then(|v| u32::try_from(v).ok()).unwrap_or(44100),
            channels: col::<i64>(r, "channels").and_then(|v| u8::try_from(v).ok()).unwrap_or(2),
            name_tag: col(r, "name_tag").unwrap_or_default(),
            description: col(r, "description").unwrap_or_default(),
            genre: col(r, "genre").unwrap_or_default(),
            public: flag("public"),
        },
        secret_ref: col(r, "secret_ref"),
    }
}

fn input_from_row(r: &Row) -> InputRow {
    let flag = |name: &str, d: bool| col::<i64>(r, name).map_or(d, |v| v != 0);
    let channels: (u16, Option<u16>) =
        col::<String>(r, "channels").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or((0, Some(1)));
    InputRow {
        id: col(r, "id").unwrap_or_default(),
        device_name: col(r, "device_name").unwrap_or_default(),
        channels,
        name: col(r, "name").unwrap_or_default(),
        volume: col::<f64>(r, "volume").filter(|v| v.is_finite()).map_or(1.0, |v| v.clamp(0.0, 1.0)),
        mute: flag("mute", false),
        to_program: flag("to_program", true),
        monitor: flag("monitor", false),
        talkover: flag("talkover", false),
    }
}

impl Storage {
    pub fn load_stream_profiles(&self) -> Result<Vec<ProfileRow>> {
        let mut q = self.conn.prepare("SELECT * FROM stream_profiles ORDER BY id")?;
        let rows = q.query_map([], |r| Ok(profile_from_row(r)))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Inserts (`profile.id` None) or updates; returns the id.
    pub fn save_stream_profile(&self, row: &ProfileRow) -> Result<i64> {
        let p = &row.profile;
        let values = params![
            p.name, to_db(p.kind), p.host, p.port, p.mount, p.user, row.secret_ref, p.tls, to_db(p.format), p.bitrate,
            p.sample_rate, p.channels, p.name_tag, p.description, p.genre, p.public
        ];
        const COLS: &str = "name, kind, host, port, mount, user, secret_ref, tls, format, bitrate, sample_rate, channels,
                            name_tag, description, genre, public";
        match p.id {
            None => {
                self.conn.execute(
                    &format!("INSERT INTO stream_profiles ({COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"),
                    values,
                )?;
                Ok(self.conn.last_insert_rowid())
            }
            Some(id) => {
                let sets = COLS.split(',').map(|c| format!("{} = ?", c.trim())).collect::<Vec<_>>().join(", ");
                let mut q = self.conn.prepare(&format!("UPDATE stream_profiles SET {sets} WHERE id = ?"))?;
                let mut all: Vec<&dyn rusqlite::ToSql> = values.to_vec();
                all.push(&id);
                q.execute(all.as_slice())?;
                Ok(id)
            }
        }
    }

    pub fn delete_stream_profile(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM stream_profiles WHERE id = ?", [id])?;
        Ok(())
    }

    pub fn load_inputs(&self) -> Result<Vec<InputRow>> {
        let mut q = self.conn.prepare("SELECT * FROM inputs ORDER BY id")?;
        let rows = q.query_map([], |r| Ok(input_from_row(r)))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Inserts (`id` 0) or updates; returns the id.
    pub fn save_input(&self, i: &InputRow) -> Result<i64> {
        let channels = serde_json::to_string(&i.channels).expect("ints serialize");
        if i.id == 0 {
            self.conn.execute(
                "INSERT INTO inputs (device_name, channels, name, volume, mute, to_program, monitor, talkover)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                params![i.device_name, channels, i.name, i.volume, i.mute, i.to_program, i.monitor, i.talkover],
            )?;
            return Ok(self.conn.last_insert_rowid());
        }
        self.conn.execute(
            "UPDATE inputs SET device_name = ?, channels = ?, name = ?, volume = ?, mute = ?, to_program = ?,
                               monitor = ?, talkover = ? WHERE id = ?",
            params![i.device_name, channels, i.name, i.volume, i.mute, i.to_program, i.monitor, i.talkover, i.id],
        )?;
        Ok(i.id)
    }

    pub fn delete_input(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM inputs WHERE id = ?", [id])?;
        Ok(())
    }
}
