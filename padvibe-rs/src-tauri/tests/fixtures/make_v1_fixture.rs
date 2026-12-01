// Builds a database exactly as the Flutter 1.10.2 app (sqflite, version 1) leaves it.
use rusqlite::Connection;
use std::path::{Path, PathBuf};

const V1_SCHEMA: &str = "
CREATE TABLE pad_groups (id TEXT PRIMARY KEY, name TEXT NOT NULL);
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
    output_channels TEXT,
    filter_type TEXT DEFAULT 'none',
    filter_frequency REAL DEFAULT 20000.0,
    FOREIGN KEY (group_id) REFERENCES pad_groups (id) ON DELETE CASCADE
);
CREATE TABLE faders (id TEXT PRIMARY KEY, name TEXT NOT NULL, volume REAL DEFAULT 1.0, midi_cc INTEGER);
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT);
";

/// Creates `<dir>/padvibe.db` (user_version 1) and returns its path.
///
/// Groups, in rowid order: `default`, then `1700000000000` (sorts first by primary key).
/// default/0 "Kick": device 3, channels [0,1]; default/1: only the NOT NULL columns set;
/// default/2: channels "not json", no device; 1700000000000/0 "Rain": plain.
pub fn make_v1(dir: &Path) -> PathBuf {
    let path = dir.join("padvibe.db");
    let c = Connection::open(&path).unwrap();
    c.execute_batch(V1_SCHEMA).unwrap();
    c.execute_batch(
        "
INSERT INTO pad_groups (id, name) VALUES ('default', 'Default');
INSERT INTO pad_groups (id, name) VALUES ('1700000000000', 'Ambience');
INSERT INTO pads (group_id, idx, name, color, path, is_looping, keyboard_shortcut, midi_note,
                  volume, is_background, fader_id, device_id, output_channels, filter_type,
                  filter_frequency)
  VALUES ('default', 0, 'Kick', 4278190335, '/lib/kick.wav', 1, 'K', 10036, 0.5, 1, 'f1', 3,
          '[0,1]', 'lowpass', 800.0);
INSERT INTO pads (group_id, idx, name, color, is_looping, volume, is_background, filter_type,
                  filter_frequency)
  VALUES ('default', 1, 'Null Pad', NULL, NULL, NULL, NULL, NULL, NULL);
INSERT INTO pads (group_id, idx, name, output_channels) VALUES ('default', 2, 'Bad Json', 'not json');
INSERT INTO pads (group_id, idx, name, path) VALUES ('1700000000000', 0, 'Rain', '/lib/rain.wav');
INSERT INTO faders (id, name, volume, midi_cc) VALUES ('f1', 'Music', 0.5, 7);
INSERT INTO settings (key, value) VALUES ('themeMode', 'ThemeMode.dark');
INSERT INTO settings (key, value) VALUES ('gridColumns', '6');
INSERT INTO settings (key, value) VALUES ('selectedAudioDeviceId', '3');
INSERT INTO settings (key, value) VALUES ('selectedAudioDeviceName', 'Built-in Output');
PRAGMA user_version = 1;
",
    )
    .unwrap();
    path
}
