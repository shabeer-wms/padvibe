use padvibe_lib::model::{Fader, FilterType, Pad, PadGroup, PadKind, PlayMode, Settings, ThemeMode};
use padvibe_lib::storage::Storage;
use rusqlite::Connection;

fn open() -> (tempfile::TempDir, Storage) {
    let dir = tempfile::tempdir().unwrap();
    let (storage, _) = Storage::open(dir.path()).unwrap();
    (dir, storage)
}

fn group(id: &str, pads: usize) -> PadGroup {
    PadGroup { id: id.into(), name: format!("G {id}"), pads: (1..=pads).map(Pad::empty).collect() }
}

fn raw(dir: &tempfile::TempDir) -> Connection {
    Connection::open(dir.path().join("padvibe.db")).unwrap()
}

#[test]
fn save_pad_updates_only_that_row() {
    let (dir, storage) = open();
    storage.save_group(&group("g", 3), 0).unwrap();
    let rowids = |c: &Connection| -> Vec<i64> {
        let mut q = c.prepare("SELECT id FROM pads ORDER BY idx").unwrap();
        q.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    let before = rowids(&raw(&dir));

    let pad = Pad { name: "Changed".into(), volume: 0.25, ..Pad::empty(2) };
    storage.save_pad("g", 1, &pad).unwrap();

    assert_eq!(rowids(&raw(&dir)), before);
    let pads = storage.load_groups().unwrap().remove(0).pads;
    assert_eq!(pads[1], pad);
    assert_eq!(pads[0].name, "Pad 1");
    assert_eq!(pads[2].name, "Pad 3");
}

#[test]
fn delete_group_cascades_pads() {
    let (dir, storage) = open();
    storage.save_group(&group("a", 2), 0).unwrap();
    storage.save_group(&group("b", 2), 1).unwrap();
    storage.delete_group("a").unwrap();
    let count: i64 = raw(&dir).query_row("SELECT COUNT(*) FROM pads WHERE group_id = 'a'", [], |r| r.get(0)).unwrap();
    assert_eq!(count, 0);
    let groups = storage.load_groups().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].pads.len(), 2);
}

#[test]
fn group_positions_roundtrip_after_reorder() {
    let (_dir, storage) = open();
    for (i, id) in ["a", "b", "c"].iter().enumerate() {
        storage.save_group(&group(id, 1), i).unwrap();
    }
    for (i, id) in ["c", "a", "b"].iter().enumerate() {
        storage.save_group(&group(id, 1), i).unwrap();
    }
    let ids: Vec<_> = storage.load_groups().unwrap().into_iter().map(|g| g.id).collect();
    assert_eq!(ids, ["c", "a", "b"]);
}

#[test]
fn save_group_drops_pads_past_the_end() {
    let (_dir, storage) = open();
    storage.save_group(&group("g", 4), 0).unwrap();
    storage.save_group(&group("g", 2), 0).unwrap();
    assert_eq!(storage.load_groups().unwrap()[0].pads.len(), 2);
}

#[test]
fn pad_roundtrip_keeps_every_field() {
    let (_dir, storage) = open();
    storage.save_fader(&Fader { id: "f1".into(), name: "F".into(), volume: 0.5, midi_cc: Some(7) }).unwrap();
    let pad = Pad {
        name: "Full".into(),
        path: Some("/lib/a.wav".into()),
        color: Some(0xFF112233),
        is_looping: true,
        keyboard_shortcut: Some("Q".into()),
        midi_note: Some(0x0123),
        volume: 0.4,
        is_background: true,
        fader_id: Some("f1".into()),
        device_id: Some(3),
        device_name: Some("USB Interface".into()),
        output_channels: Some(vec![0, 1]),
        filter_type: FilterType::LowPass,
        filter_frequency: 4200.0,
        play_mode: PlayMode::Restart,
        fade_in_ms: 250,
        fade_out_ms: 750,
        choke_group: Some(4),
        kind: PadKind::Sample,
        trim_start: 0.5,
        trim_end: Some(2.5),
        follow_next: true,
        send_program: false,
        program_volume: 0.6,
    };
    let mut g = group("g", 2);
    g.pads[1] = pad.clone();
    storage.save_group(&g, 0).unwrap();
    assert_eq!(storage.load_groups().unwrap()[0].pads[1], pad);
}

#[test]
fn fader_save_update_and_delete_unlinks_pads() {
    let (_dir, storage) = open();
    let mut f = Fader { id: "f".into(), name: "One".into(), volume: 1.0, midi_cc: None };
    storage.save_fader(&f).unwrap();
    f.volume = 0.3;
    f.midi_cc = Some(21);
    storage.save_fader(&f).unwrap();
    assert_eq!(storage.load_faders().unwrap(), vec![f]);

    let mut g = group("g", 1);
    g.pads[0].fader_id = Some("f".into());
    g.pads[0].volume = 0.3;
    storage.save_group(&g, 0).unwrap();
    storage.delete_fader("f").unwrap();
    assert!(storage.load_faders().unwrap().is_empty());
    let pad = &storage.load_groups().unwrap()[0].pads[0];
    assert_eq!((pad.fader_id.as_deref(), pad.volume), (None, 0.3));
}

#[test]
fn settings_roundtrip_keeps_flutter_formats() {
    let (dir, storage) = open();
    let s = Settings {
        selected_audio_device_id: Some(4),
        selected_audio_device_name: Some("Speakers".into()),
        remote_endpoint_url: "http://x/y".into(),
        webhook_interval_ms: 2500,
        grid_columns: 8,
        theme_mode: ThemeMode::Dark,
        midi_device_name: Some("Launchpad".into()),
        pad_remaining: false,
        global_hotkeys: true,
    };
    storage.save_settings(&s).unwrap();
    assert_eq!(storage.load_settings().unwrap(), s);

    let get = |k: &str| -> String {
        raw(&dir).query_row("SELECT value FROM settings WHERE key = ?", [k], |r| r.get(0)).unwrap()
    };
    assert_eq!(get("themeMode"), "ThemeMode.dark");
    assert_eq!(get("gridColumns"), "8");
    assert_eq!(get("webhookIntervalMs"), "2500");
    assert_eq!(get("selectedAudioDeviceId"), "4");

    storage.set_setting("gridColumns", "10").unwrap();
    assert_eq!(storage.load_settings().unwrap().grid_columns, 10);

    storage.save_settings(&Settings::default()).unwrap();
    assert_eq!(storage.load_settings().unwrap(), Settings::default());
}

#[test]
fn failed_write_returns_error_not_panic() {
    let (_dir, storage) = open();
    storage.save_group(&group("g", 1), 0).unwrap();
    storage.force_query_only().unwrap();
    assert!(storage.save_pad("g", 0, &Pad::empty(1)).is_err());
    assert!(storage.save_group(&group("h", 1), 1).is_err());
    assert!(storage.save_fader(&Fader { id: "f".into(), name: "F".into(), volume: 1.0, midi_cc: None }).is_err());
    assert!(storage.set_setting("k", "v").is_err());
    assert!(storage.delete_group("g").is_err());
    assert_eq!(storage.load_groups().unwrap().len(), 1);
}
