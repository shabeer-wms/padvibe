//! v2 schema additions for broadcast: pad send columns (added in place to early v2 files),
//! `stream_profiles` without a password column, `inputs`.

use padvibe_lib::model::{Pad, PadGroup};
use padvibe_lib::storage::broadcast::{InputRow, ProfileFormat, ProfileKind, ProfileRow, StreamProfile};
use padvibe_lib::storage::Storage;

#[test]
fn early_v2_files_get_the_pad_send_columns_defaulting_on() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (s, _) = Storage::open(dir.path()).unwrap();
        s.save_group(&PadGroup { id: "g".into(), name: "G".into(), pads: vec![Pad::empty(1)] }, 0).unwrap();
    }
    let conn = rusqlite::Connection::open(dir.path().join("padvibe.db")).unwrap();
    conn.execute_batch("ALTER TABLE pads DROP COLUMN send_program; ALTER TABLE pads DROP COLUMN program_volume;").unwrap();
    drop(conn);
    let (s, _) = Storage::open(dir.path()).unwrap();
    let pad = &s.load_groups().unwrap()[0].pads[0];
    assert_eq!((pad.send_program, pad.program_volume), (false, 1.0));
}

#[test]
fn profiles_and_inputs_round_trip_without_a_password_column() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = Storage::open(dir.path()).unwrap();
    let mut row = ProfileRow {
        profile: StreamProfile {
            id: None,
            name: "Main".into(),
            kind: ProfileKind::LibretimeShow,
            host: "radio.test".into(),
            port: 8002,
            mount: "/show".into(),
            user: "dj".into(),
            tls: true,
            format: ProfileFormat::Opus,
            bitrate: 96,
            sample_rate: 48000,
            channels: 1,
            name_tag: "PadVibe".into(),
            description: "d".into(),
            genre: "g".into(),
            public: true,
        },
        secret_ref: Some("profile-1".into()),
    };
    let id = s.save_stream_profile(&row).unwrap();
    row.profile.id = Some(id);
    assert_eq!(s.load_stream_profiles().unwrap(), vec![row.clone()]);
    row.profile.port = 9000;
    row.secret_ref = None;
    assert_eq!(s.save_stream_profile(&row).unwrap(), id);
    assert_eq!(s.load_stream_profiles().unwrap(), vec![row]);
    let conn = rusqlite::Connection::open(dir.path().join("padvibe.db")).unwrap();
    let cols: Vec<String> =
        conn.prepare("PRAGMA table_info(stream_profiles)").unwrap().query_map([], |r| r.get(1)).unwrap().map(Result::unwrap).collect();
    assert!(!cols.iter().any(|c| c.contains("pass")), "{cols:?}");

    let mut input = InputRow {
        id: 0,
        device_name: "Dante".into(),
        channels: (12, None),
        name: "Studio".into(),
        volume: 0.7,
        mute: true,
        to_program: false,
        monitor: true,
        talkover: true,
    };
    input.id = s.save_input(&input).unwrap();
    assert_eq!(s.load_inputs().unwrap(), vec![input.clone()]);
    s.delete_input(input.id).unwrap();
    s.delete_stream_profile(id).unwrap();
    assert!(s.load_inputs().unwrap().is_empty() && s.load_stream_profiles().unwrap().is_empty());
}
