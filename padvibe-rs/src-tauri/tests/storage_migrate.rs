#[path = "fixtures/make_v1_fixture.rs"]
mod make_v1_fixture;

use padvibe_lib::model::{FilterType, ThemeMode};
use padvibe_lib::storage::{Storage, StorageError};
use rusqlite::Connection;
use make_v1_fixture::make_v1;
use std::fs;

fn user_version(path: &std::path::Path) -> i32 {
    Connection::open(path).unwrap().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap()
}

#[test]
fn v1_opens_and_migrates_to_user_version_2() {
    let dir = tempfile::tempdir().unwrap();
    let db = make_v1(dir.path());
    let original = fs::read(&db).unwrap();

    let (storage, report) = Storage::open(dir.path()).unwrap();

    assert_eq!(report.migrated_from, Some(1));
    assert_eq!(user_version(&db), 2);
    let bak = dir.path().join("padvibe.db.v1.bak");
    assert_eq!(fs::read(bak).unwrap(), original);
    drop(storage);
    let (_, again) = Storage::open(dir.path()).unwrap();
    assert_eq!(again.migrated_from, None);
}

#[test]
fn fresh_folder_creates_v2_without_backup() {
    let dir = tempfile::tempdir().unwrap();
    let (storage, report) = Storage::open(dir.path()).unwrap();
    assert_eq!(report.migrated_from, None);
    assert_eq!(user_version(&dir.path().join("padvibe.db")), 2);
    assert!(!dir.path().join("padvibe.db.v1.bak").exists());
    assert!(storage.load_groups().unwrap().is_empty());
    let s = storage.load_settings().unwrap();
    assert_eq!((s.webhook_interval_ms, s.grid_columns), (1000, 5));
    assert_eq!(s.theme_mode, ThemeMode::System);
}

#[test]
fn groups_load_in_original_order_via_position() {
    let dir = tempfile::tempdir().unwrap();
    make_v1(dir.path());
    let (storage, _) = Storage::open(dir.path()).unwrap();
    let groups = storage.load_groups().unwrap();
    let ids: Vec<_> = groups.iter().map(|g| g.id.as_str()).collect();
    assert_eq!(ids, ["default", "1700000000000"]);
    assert_eq!(groups[0].name, "Default");
    let names: Vec<_> = groups[0].pads.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Kick", "Null Pad", "Bad Json"]);
}

#[test]
fn pad_devices_reset_on_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    make_v1(dir.path());
    let (storage, report) = Storage::open(dir.path()).unwrap();
    assert_eq!(report.reset_pad_devices, 1);
    let kick = &storage.load_groups().unwrap()[0].pads[0];
    assert_eq!(kick.device_id, None);
    assert_eq!(kick.output_channels, None);
    // everything else on the pad survives
    assert_eq!(kick.path.as_deref(), Some("/lib/kick.wav"));
    assert_eq!(kick.color, Some(4278190335));
    assert!(kick.is_looping && kick.is_background);
    assert_eq!(kick.keyboard_shortcut.as_deref(), Some("K"));
    assert_eq!(kick.midi_note, Some(10036));
    assert!((kick.volume - 0.5f64.cbrt()).abs() < 1e-9); // fixture 0.5 linear -> position (Task 3b)
    assert_eq!(kick.fader_id.as_deref(), Some("f1"));
    assert_eq!(kick.filter_type, FilterType::LowPass);
    assert_eq!(kick.filter_frequency, 800.0);
    // the global device setting is untouched
    let s = storage.load_settings().unwrap();
    assert_eq!(s.selected_audio_device_name.as_deref(), Some("Built-in Output"));
    assert_eq!(s.selected_audio_device_id, Some(3));
}

#[test]
fn null_and_invalid_columns_use_defaults() {
    let dir = tempfile::tempdir().unwrap();
    make_v1(dir.path());
    let (storage, _) = Storage::open(dir.path()).unwrap();
    let pads = &storage.load_groups().unwrap()[0].pads;

    let null_pad = &pads[1];
    assert_eq!(null_pad.path, None);
    assert!(!null_pad.is_looping && !null_pad.is_background);
    assert_eq!(null_pad.volume, 1.0);
    assert_eq!(null_pad.color, Some(0xFFB0BEC5));
    assert_eq!(null_pad.filter_type, FilterType::None);
    assert_eq!(null_pad.filter_frequency, 20000.0);
    assert_eq!(null_pad.output_channels, None);

    assert_eq!(pads[2].output_channels, None);

    let faders = storage.load_faders().unwrap();
    assert_eq!(faders.len(), 1);
    assert_eq!((faders[0].id.as_str(), faders[0].midi_cc), ("f1", Some(7)));
    assert!((faders[0].volume - 0.5f64.cbrt()).abs() < 1e-9); // fixture 0.5 linear -> position (Task 3b)

    let s = storage.load_settings().unwrap();
    assert_eq!(s.grid_columns, 6);
    assert_eq!(s.theme_mode, ThemeMode::Dark);
    assert_eq!(s.webhook_interval_ms, 1000);
    assert_eq!(s.remote_endpoint_url, "");
    assert_eq!(s.midi_device_name, None);
}

#[test]
fn theme_unknown_string_is_system() {
    let dir = tempfile::tempdir().unwrap();
    make_v1(dir.path());
    Connection::open(dir.path().join("padvibe.db"))
        .unwrap()
        .execute("UPDATE settings SET value = 'ThemeMode.sepia' WHERE key = 'themeMode'", [])
        .unwrap();
    let (storage, _) = Storage::open(dir.path()).unwrap();
    assert_eq!(storage.load_settings().unwrap().theme_mode, ThemeMode::System);
}

#[test]
fn future_version_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let db = make_v1(dir.path());
    Connection::open(&db).unwrap().execute_batch("PRAGMA user_version = 3").unwrap();
    let before = fs::read(&db).unwrap();

    let err = Storage::open(dir.path()).err().unwrap();

    assert!(matches!(err, StorageError::NewerVersion(3)));
    assert_eq!(fs::read(&db).unwrap(), before);
    assert!(!dir.path().join("padvibe.db.v1.bak").exists());
}

#[test]
fn duplicate_pad_slots_are_deduped_on_migration() {
    let dir = tempfile::tempdir().unwrap();
    let db = make_v1(dir.path());
    Connection::open(&db)
        .unwrap()
        .execute("INSERT INTO pads (group_id, idx, name) VALUES ('default', 0, 'Dup')", [])
        .unwrap();
    let (storage, _) = Storage::open(dir.path()).unwrap();
    let pads = &storage.load_groups().unwrap()[0].pads;
    assert_eq!(pads.len(), 3);
    assert_eq!(pads[0].name, "Kick");
    // the unique index is in place for upserts
    let c = Connection::open(&db).unwrap();
    let r = c.execute("INSERT INTO pads (group_id, idx, name) VALUES ('default', 0, 'Again')", []);
    assert!(r.is_err());
}

#[test]
fn legacy_pads_json_imported_only_when_empty() {
    let json = r#"{"selectedAudioDeviceName":"Old","gridColumns":8,
        "groups":[{"id":"default","name":"Default","pads":[
            {"name":"Snare","path":"/a.wav","isLooping":true,"volume":0.25,"deviceId":9,"outputChannels":[0]},
            {}]}]}"#;

    // empty database + pads.json -> imported
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("pads.json"), json).unwrap();
    let (storage, _) = Storage::open(dir.path()).unwrap();
    let groups = storage.load_groups().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].pads[0].name, "Snare");
    assert!(groups[0].pads[0].is_looping);
    assert!((groups[0].pads[0].volume - 0.6299605249474366).abs() < 1e-9); // 0.25 linear -> position
    assert_eq!(groups[0].pads[0].device_id, None);
    assert_eq!(groups[0].pads[1].name, "Pad");
    let s = storage.load_settings().unwrap();
    assert_eq!(s.selected_audio_device_name.as_deref(), Some("Old"));
    assert_eq!(s.grid_columns, 8);

    // old flat `pads` shape -> one Default group
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("pads.json"), r#"{"pads":[{"name":"Solo"}]}"#).unwrap();
    let (storage, _) = Storage::open(dir.path()).unwrap();
    let groups = storage.load_groups().unwrap();
    assert_eq!((groups[0].id.as_str(), groups[0].name.as_str()), ("default", "Default"));
    assert_eq!(groups[0].pads[0].name, "Solo");

    // database that already has groups -> ignored
    let dir = tempfile::tempdir().unwrap();
    make_v1(dir.path());
    fs::write(dir.path().join("pads.json"), json).unwrap();
    let (storage, _) = Storage::open(dir.path()).unwrap();
    let groups = storage.load_groups().unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].pads[0].name, "Kick");

    // garbage pads.json never breaks open
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("pads.json"), "{ not json").unwrap();
    let (storage, _) = Storage::open(dir.path()).unwrap();
    assert!(storage.load_groups().unwrap().is_empty());
}

#[test]
fn legacy_pads_json_unity_and_silence_keep_their_positions() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("pads.json"),
        r#"{"pads":[{"name":"Full","volume":1.0},{"name":"Mute","volume":0.0},{"name":"Hot","volume":3.0},{"name":"Neg","volume":-1.0},{"name":"Default"}]}"#,
    )
    .unwrap();
    let (storage, _) = Storage::open(dir.path()).unwrap();
    let vols: Vec<f64> = storage.load_groups().unwrap()[0].pads.iter().map(|p| p.volume).collect();
    assert_eq!(vols, [1.0, 0.0, 1.0, 0.0, 1.0]);
}

#[cfg(unix)]
#[test]
fn read_only_folder_reports_io_error() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("ro");
    fs::create_dir(&sub).unwrap();
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o555)).unwrap();
    let result = Storage::open(&sub);
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(result, Err(StorageError::Io(_)) | Err(StorageError::Sqlite(_))));
}

const CBRT_HALF: f64 = 0.7937005259840998;

fn set_v1_volumes(db: &std::path::Path, sql: &str) {
    Connection::open(db).unwrap().execute_batch(sql).unwrap();
}

#[test]
fn migration_converts_linear_volume_to_fader_position() {
    let dir = tempfile::tempdir().unwrap();
    let db = make_v1(dir.path());
    set_v1_volumes(
        &db,
        "UPDATE pads SET volume = 0.125 WHERE name = 'Rain';
         UPDATE pads SET volume = 1.0 WHERE name = 'Kick';
         UPDATE pads SET volume = 0.0 WHERE name = 'Bad Json';
         UPDATE faders SET volume = 0.5 WHERE id = 'f1';
         INSERT INTO faders (id, name, volume) VALUES ('f2', 'Quarter', 0.125);",
    );
    let (storage, _) = Storage::open(dir.path()).unwrap();
    let groups = storage.load_groups().unwrap();
    let v = |g: usize, i: usize| groups[g].pads[i].volume;
    assert!((v(1, 0) - 0.5).abs() < 1e-9);
    assert!((v(0, 0) - 1.0).abs() < 1e-9);
    assert_eq!(v(0, 2), 0.0);
    let faders = storage.load_faders().unwrap();
    assert!((faders.iter().find(|f| f.id == "f1").unwrap().volume - CBRT_HALF).abs() < 1e-9);
    assert!((faders.iter().find(|f| f.id == "f2").unwrap().volume - 0.5).abs() < 1e-9);
}

#[test]
fn migration_clamps_invalid_volumes() {
    let dir = tempfile::tempdir().unwrap();
    let db = make_v1(dir.path());
    set_v1_volumes(
        &db,
        "UPDATE pads SET volume = -0.5 WHERE name = 'Kick';
         UPDATE pads SET volume = 2.0 WHERE name = 'Rain';
         UPDATE faders SET volume = -3 WHERE id = 'f1';
         INSERT INTO faders (id, name, volume) VALUES ('hot', 'Hot', 8.0);
         INSERT INTO faders (id, name, volume) VALUES ('nul', 'Null', NULL);",
    );
    let (storage, _) = Storage::open(dir.path()).unwrap();
    let groups = storage.load_groups().unwrap();
    assert_eq!(groups[0].pads[0].volume, 0.0);
    assert_eq!(groups[1].pads[0].volume, 1.0);
    assert_eq!(groups[0].pads[1].volume, 1.0); // NULL stays NULL -> loader default
    let faders = storage.load_faders().unwrap();
    let vol = |id: &str| faders.iter().find(|f| f.id == id).unwrap().volume;
    assert_eq!((vol("f1"), vol("hot"), vol("nul")), (0.0, 1.0, 1.0));
    let raw: Option<f64> = Connection::open(dir.path().join("padvibe.db"))
        .unwrap()
        .query_row("SELECT volume FROM pads WHERE name = 'Null Pad'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(raw, None);
}

#[test]
fn second_open_does_not_convert_again() {
    let dir = tempfile::tempdir().unwrap();
    let db = make_v1(dir.path());
    set_v1_volumes(&db, "UPDATE pads SET volume = 0.125 WHERE name = 'Rain'");
    let original = fs::read(&db).unwrap();
    let volumes = |s: &Storage| {
        let pads: Vec<f64> = s.load_groups().unwrap().iter().flat_map(|g| g.pads.iter().map(|p| p.volume)).collect();
        (pads, s.load_faders().unwrap().iter().map(|f| f.volume).collect::<Vec<_>>())
    };
    let (first, _) = Storage::open(dir.path()).unwrap();
    let after_first = volumes(&first);
    assert!((first.load_groups().unwrap()[1].pads[0].volume - 0.5).abs() < 1e-9); // Rain 0.125 -> 0.5
    drop(first);
    let (second, report) = Storage::open(dir.path()).unwrap();
    assert_eq!(report.migrated_from, None);
    assert_eq!(volumes(&second), after_first);
    // the backup keeps the original, unconverted bytes (and thus the 0.125 linear value)
    let bak = dir.path().join("padvibe.db.v1.bak");
    assert_eq!(fs::read(&bak).unwrap(), original);
    let linear: f64 = Connection::open(bak)
        .unwrap()
        .query_row("SELECT volume FROM pads WHERE name = 'Rain'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(linear, 0.125);
}
