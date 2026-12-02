use crate::model::{Pad, PadGroup};
use crate::storage::SCHEMA_VERSION;
use rusqlite::functions::FunctionFlags;
use rusqlite::types::ValueRef;
use rusqlite::{params, Connection, Transaction};
use serde_json::Value;
use std::path::Path;

const SCHEMA_V2: &str = "
CREATE TABLE pad_groups (id TEXT PRIMARY KEY, name TEXT NOT NULL, position INTEGER);
CREATE TABLE pads (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    group_id TEXT NOT NULL,
    idx INTEGER NOT NULL,
    name TEXT NOT NULL,
    color INTEGER,
    path TEXT,
    is_looping INTEGER DEFAULT 0,
    keyboard_shortcut TEXT,
    midi_note INTEGER,
    volume REAL DEFAULT 1.0,
    is_background INTEGER DEFAULT 0,
    fader_id TEXT,
    device_id INTEGER,
    device_name TEXT,
    output_channels TEXT,
    filter_type TEXT DEFAULT 'none',
    filter_frequency REAL DEFAULT 20000.0,
    play_mode TEXT NOT NULL DEFAULT 'toggle',
    fade_in_ms INTEGER NOT NULL DEFAULT 0,
    fade_out_ms INTEGER NOT NULL DEFAULT 0,
    choke_group INTEGER,
    kind TEXT NOT NULL DEFAULT 'sample',
    trim_start REAL NOT NULL DEFAULT 0,
    trim_end REAL,
    follow_next INTEGER NOT NULL DEFAULT 0,
    send_program INTEGER NOT NULL DEFAULT 0,
    program_volume REAL NOT NULL DEFAULT 1,
    FOREIGN KEY (group_id) REFERENCES pad_groups (id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX pads_group_idx ON pads (group_id, idx);
CREATE TABLE faders (id TEXT PRIMARY KEY, name TEXT NOT NULL, volume REAL DEFAULT 1.0, midi_cc INTEGER);
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT);
";

/// (name, definition) of the pad-feature columns.
const FEATURE_COLUMNS: [(&str, &str); 10] = [
    ("play_mode", "TEXT NOT NULL DEFAULT 'toggle'"),
    ("fade_in_ms", "INTEGER NOT NULL DEFAULT 0"),
    ("fade_out_ms", "INTEGER NOT NULL DEFAULT 0"),
    ("choke_group", "INTEGER"),
    ("kind", "TEXT NOT NULL DEFAULT 'sample'"),
    ("trim_start", "REAL NOT NULL DEFAULT 0"),
    ("trim_end", "REAL"),
    ("follow_next", "INTEGER NOT NULL DEFAULT 0"),
    ("send_program", "INTEGER NOT NULL DEFAULT 0"),
    ("program_volume", "REAL NOT NULL DEFAULT 1"),
];

fn add_feature_columns(tx: &Transaction) -> rusqlite::Result<()> {
    let have: Vec<String> =
        tx.prepare("PRAGMA table_info(pads)")?.query_map([], |r| r.get(1))?.collect::<rusqlite::Result<_>>()?;
    for (name, def) in FEATURE_COLUMNS {
        if !have.iter().any(|c| c == name) {
            tx.execute_batch(&format!("ALTER TABLE pads ADD COLUMN {name} {def}"))?;
        }
    }
    Ok(())
}

/// A v2 database written before the pad-feature columns existed (early dev builds), upgraded in
/// place; `user_version` stays 2. A no-op when all columns are present.
pub(super) fn ensure_feature_columns(conn: &mut Connection) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    add_feature_columns(&tx)?;
    tx.commit()
}

pub(super) fn has_v1_tables(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'pad_groups')", [], |r| r.get(0))
}

pub(super) fn create_v2(conn: &mut Connection) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    tx.execute_batch(SCHEMA_V2)?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()
}

/// One transaction. Returns how many pads had a per-pad output device that was reset
/// (device ids came from the old Python sidecar and mean nothing to the native engine).
pub(super) fn v1_to_v2(conn: &mut Connection) -> rusqlite::Result<usize> {
    // v1 stores linear gain; v2 stores fader positions p = cbrt(gain), clamped to [0, 1].
    // NULL (and non-numeric) stays NULL so the loaders' default of 1.0 applies. Registered here
    // because the bundled SQLite may lack the optional math functions.
    conn.create_scalar_function("gain_to_position", 1, FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, |ctx| {
        Ok(match ctx.get_raw(0) {
            ValueRef::Integer(i) => Some((i as f64).cbrt().clamp(0.0, 1.0)),
            ValueRef::Real(r) => Some(if r.is_nan() { 0.0 } else { r.cbrt().clamp(0.0, 1.0) }),
            _ => None,
        })
    })?;
    let tx = conn.transaction()?;
    tx.execute_batch(
        "ALTER TABLE pad_groups ADD COLUMN position INTEGER;
         UPDATE pad_groups SET position = (SELECT COUNT(*) FROM pad_groups g WHERE g.rowid < pad_groups.rowid);
         ALTER TABLE pads ADD COLUMN device_name TEXT;
         DELETE FROM pads WHERE id NOT IN (SELECT MIN(id) FROM pads GROUP BY group_id, idx);
         CREATE UNIQUE INDEX pads_group_idx ON pads (group_id, idx);
         UPDATE pads SET volume = gain_to_position(volume);
         UPDATE faders SET volume = gain_to_position(volume);",
    )?;
    add_feature_columns(&tx)?;
    let reset = tx.execute("UPDATE pads SET device_id = NULL, output_channels = NULL WHERE device_id IS NOT NULL", [])?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(reset)
}

/// The 1.x `pads.json` import: only when `pad_groups` is empty. An unreadable or malformed
/// file is skipped, as the Flutter app did.
pub(super) fn import_legacy_json(conn: &mut Connection, dir: &Path) -> rusqlite::Result<()> {
    let Ok(text) = std::fs::read_to_string(dir.join("pads.json")) else { return Ok(()) };
    let groups_exist: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM pad_groups)", [], |r| r.get(0))?;
    if groups_exist {
        return Ok(());
    }
    let data: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("pads.json is not valid JSON: {e}");
            return Ok(());
        }
    };
    let groups: Vec<PadGroup> = if let Some(g) = data.get("groups") {
        serde_json::from_value(g.clone()).unwrap_or_default()
    } else if let Some(p) = data.get("pads") {
        let pads = serde_json::from_value(p.clone()).unwrap_or_default();
        vec![PadGroup { id: "default".into(), name: "Default".into(), pads }]
    } else {
        Vec::new()
    };

    let tx = conn.transaction()?;
    for key in ["selectedAudioDeviceId", "selectedAudioDeviceName", "remoteEndpointUrl", "webhookIntervalMs", "gridColumns"] {
        let value = match data.get(key) {
            None | Some(Value::Null) => continue,
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
        };
        tx.execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)", params![key, value])?;
    }
    for (position, group) in groups.iter().enumerate() {
        insert_group(&tx, position, group)?;
    }
    tx.commit()
}

fn insert_group(tx: &Transaction, position: usize, group: &PadGroup) -> rusqlite::Result<()> {
    tx.execute("INSERT INTO pad_groups (id, name, position) VALUES (?, ?, ?)", params![group.id, group.name, position as i64])?;
    for (idx, pad) in group.pads.iter().enumerate() {
        insert_pad(tx, &group.id, idx, pad)?;
    }
    Ok(())
}

fn insert_pad(tx: &Transaction, group_id: &str, idx: usize, p: &Pad) -> rusqlite::Result<()> {
    // Legacy device ids are from the old audio backend; never carry them over. pads.json volumes
    // are 1.x linear gains, so convert to a fader position (only this import path uses insert_pad).
    let volume = if p.volume.is_finite() { p.volume.cbrt().clamp(0.0, 1.0) } else { 0.0 };
    tx.execute(
        "INSERT INTO pads (group_id, idx, name, color, path, is_looping, keyboard_shortcut, midi_note,
                           volume, is_background, fader_id, filter_type, filter_frequency)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![
            group_id, idx as i64, p.name, p.color, p.path, p.is_looping, p.keyboard_shortcut, p.midi_note,
            volume, p.is_background, p.fader_id, p.filter_type.as_db(), p.filter_frequency
        ],
    )?;
    Ok(())
}
