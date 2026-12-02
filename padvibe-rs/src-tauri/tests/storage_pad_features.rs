#[path = "fixtures/make_v1_fixture.rs"]
mod make_v1_fixture;

use make_v1_fixture::make_v1;
use padvibe_lib::model::{Pad, PadGroup, PadKind, PlayMode, Settings};
use padvibe_lib::storage::Storage;
use rusqlite::Connection;

fn open() -> (tempfile::TempDir, Storage) {
    let dir = tempfile::tempdir().unwrap();
    let (storage, _) = Storage::open(dir.path()).unwrap();
    (dir, storage)
}

fn raw(dir: &tempfile::TempDir) -> Connection {
    Connection::open(dir.path().join("padvibe.db")).unwrap()
}

fn one_pad(storage: &Storage, pad: &Pad) -> Pad {
    storage.save_group(&PadGroup { id: "g".into(), name: "G".into(), pads: vec![pad.clone()] }, 0).unwrap();
    storage.load_groups().unwrap().remove(0).pads.remove(0)
}

#[test]
fn defaults() {
    let p = Pad::empty(1);
    assert_eq!(p.play_mode, PlayMode::Toggle);
    assert_eq!((p.fade_in_ms, p.fade_out_ms, p.choke_group), (0, 0, None));
    assert_eq!(p.kind, PadKind::Sample);
    assert_eq!((p.trim_start, p.trim_end, p.follow_next), (0.0, None, false));
    let s = Settings::default();
    assert!(s.pad_remaining && !s.global_hotkeys);
}

#[test]
fn serde_names() {
    assert_eq!(serde_json::to_string(&PlayMode::Hold).unwrap(), "\"hold\"");
    assert_eq!(serde_json::to_string(&PadKind::StopAll).unwrap(), "\"stopAll\"");
    assert_eq!(serde_json::to_string(&PadKind::Sample).unwrap(), "\"sample\"");
}

#[test]
fn every_new_column_round_trips() {
    let (_d, storage) = open();
    for mode in [PlayMode::Toggle, PlayMode::Restart, PlayMode::Stop, PlayMode::Ignore, PlayMode::Hold] {
        let pad = Pad {
            play_mode: mode,
            fade_in_ms: 1500,
            fade_out_ms: 10000,
            choke_group: Some(8),
            kind: PadKind::StopAll,
            trim_start: 1.25,
            trim_end: Some(9.5),
            follow_next: true,
            ..Pad::empty(1)
        };
        assert_eq!(one_pad(&storage, &pad), pad);
    }
}

#[test]
fn settings_round_trip() {
    let (_d, storage) = open();
    let s = Settings { pad_remaining: false, global_hotkeys: true, ..Settings::default() };
    storage.save_settings(&s).unwrap();
    assert_eq!(storage.load_settings().unwrap(), s);
    let s = Settings::default();
    storage.save_settings(&s).unwrap();
    assert_eq!(storage.load_settings().unwrap(), s);
}

#[test]
fn out_of_range_values_are_clamped_on_load() {
    let (dir, storage) = open();
    storage.save_group(&PadGroup { id: "g".into(), name: "G".into(), pads: vec![Pad::empty(1), Pad::empty(2), Pad::empty(3)] }, 0).unwrap();
    let c = raw(&dir);
    c.execute("UPDATE pads SET fade_in_ms = 99999, fade_out_ms = -5, choke_group = 0, trim_start = -3.0, trim_end = 4.0 WHERE idx = 0", []).unwrap();
    c.execute("UPDATE pads SET choke_group = 9, trim_start = 5.0, trim_end = 5.0 WHERE idx = 1", []).unwrap();
    c.execute("UPDATE pads SET choke_group = 3, trim_start = 5.0, trim_end = 2.0 WHERE idx = 2", []).unwrap();
    let pads = storage.load_groups().unwrap().remove(0).pads;
    assert_eq!((pads[0].fade_in_ms, pads[0].fade_out_ms, pads[0].choke_group), (10000, 0, None));
    assert_eq!((pads[0].trim_start, pads[0].trim_end), (0.0, Some(4.0)));
    assert_eq!((pads[1].choke_group, pads[1].trim_end), (None, None));
    assert_eq!((pads[2].choke_group, pads[2].trim_start, pads[2].trim_end), (Some(3), 5.0, None));
}

#[test]
fn unknown_or_null_values_use_defaults() {
    let (dir, storage) = open();
    storage.save_group(&PadGroup { id: "g".into(), name: "G".into(), pads: vec![Pad::empty(1)] }, 0).unwrap();
    raw(&dir).execute("UPDATE pads SET play_mode = 'banana', kind = 'weird', follow_next = 7", []).unwrap();
    let p = storage.load_groups().unwrap().remove(0).pads.remove(0);
    assert_eq!((p.play_mode, p.kind, p.follow_next), (PlayMode::Toggle, PadKind::Sample, false));
}

fn assert_defaults(pad: &Pad) {
    assert_eq!(pad.play_mode, PlayMode::Toggle);
    assert_eq!((pad.fade_in_ms, pad.fade_out_ms, pad.choke_group), (0, 0, None));
    assert_eq!(pad.kind, PadKind::Sample);
    assert_eq!((pad.trim_start, pad.trim_end, pad.follow_next), (0.0, None, false));
}

#[test]
fn v1_migration_gives_defaults() {
    let dir = tempfile::tempdir().unwrap();
    make_v1(dir.path());
    let (storage, _) = Storage::open(dir.path()).unwrap();
    let groups = storage.load_groups().unwrap();
    assert!(!groups[0].pads.is_empty());
    groups[0].pads.iter().for_each(assert_defaults);
    let s = storage.load_settings().unwrap();
    assert!(s.pad_remaining && !s.global_hotkeys);
}

#[test]
fn v2_without_the_columns_is_upgraded_in_place() {
    let dir = tempfile::tempdir().unwrap();
    {
        let c = Connection::open(dir.path().join("padvibe.db")).unwrap();
        c.execute_batch(
            "CREATE TABLE pad_groups (id TEXT PRIMARY KEY, name TEXT NOT NULL, position INTEGER);
             CREATE TABLE pads (id INTEGER PRIMARY KEY AUTOINCREMENT, group_id TEXT NOT NULL, idx INTEGER NOT NULL,
               name TEXT NOT NULL, color INTEGER, path TEXT, is_looping INTEGER DEFAULT 0, keyboard_shortcut TEXT,
               midi_note INTEGER, volume REAL DEFAULT 1.0, is_background INTEGER DEFAULT 0, fader_id TEXT,
               device_id INTEGER, device_name TEXT, output_channels TEXT, filter_type TEXT DEFAULT 'none',
               filter_frequency REAL DEFAULT 20000.0,
               FOREIGN KEY (group_id) REFERENCES pad_groups (id) ON DELETE CASCADE);
             CREATE UNIQUE INDEX pads_group_idx ON pads (group_id, idx);
             CREATE TABLE faders (id TEXT PRIMARY KEY, name TEXT NOT NULL, volume REAL DEFAULT 1.0, midi_cc INTEGER);
             CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT);
             INSERT INTO pad_groups VALUES ('g', 'G', 0);
             INSERT INTO pads (group_id, idx, name) VALUES ('g', 0, 'Old');
             PRAGMA user_version = 2;",
        )
        .unwrap();
    }
    let (storage, report) = Storage::open(dir.path()).unwrap();
    assert_eq!(report.migrated_from, None);
    let mut pads = storage.load_groups().unwrap().remove(0).pads;
    assert_eq!(pads[0].name, "Old");
    assert_defaults(&pads[0]);
    let v: i32 = raw(&dir).query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(v, 2);
    // and the upgraded table accepts the new values
    let pad = Pad { play_mode: PlayMode::Hold, choke_group: Some(2), ..pads.remove(0) };
    assert_eq!(one_pad(&storage, &pad), pad);
    drop(storage);
    Storage::open(dir.path()).unwrap(); // second open is a no-op
}
