//! The app shell without a window: `app::boot` on a null audio device, the commands through
//! Tauri's mock IPC, settings validation and the startup-error path.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use padvibe_lib::app::{boot, Core};
use padvibe_lib::audio::sink::{NullSinkFactory, SinkFactory};
use padvibe_lib::controller::CtlError;
use padvibe_lib::model::ThemeMode;
use padvibe_lib::snapshot::{Emitter, RecordingEmitter};
use serde_json::{json, Value};
use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::WebviewWindowBuilder;

fn write_wav(path: &Path) {
    let spec = hound::WavSpec { channels: 2, sample_rate: 48000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..48000 * 2 {
        w.write_sample(1000i16).unwrap();
    }
    w.finalize().unwrap();
}

fn start(dir: &Path) -> (Arc<Core>, Arc<RecordingEmitter>) {
    let em = Arc::new(RecordingEmitter::default());
    let sink = Arc::new(NullSinkFactory::default()) as Arc<dyn SinkFactory>;
    let core = boot(dir, sink, em.clone() as Arc<dyn Emitter>, None).unwrap();
    (core, em)
}

fn wait(what: &str, cond: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(3);
    while !cond() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn set_setting_validates_and_persists() {
    let dir = tempfile::tempdir().unwrap();
    let (core, em) = start(dir.path());
    let set = |k: &str, v: &str| core.with(|c| c.set_setting(k, v)).unwrap();
    assert_eq!(set("gridColumns", "7"), Ok(()));
    assert_eq!(core.with(|c| c.state_snapshot().settings.grid_columns).unwrap(), 6);
    set("gridColumns", "3").unwrap();
    assert_eq!(core.with(|c| c.state_snapshot().settings.grid_columns).unwrap(), 4);
    set("gridColumns", "99").unwrap();
    assert_eq!(core.with(|c| c.state_snapshot().settings.grid_columns).unwrap(), 10);
    assert_eq!(set("gridColumns", "abc"), Err(CtlError::InvalidValue));
    assert_eq!(set("colour", "red"), Err(CtlError::UnknownSetting("colour".into())));
    assert_eq!(CtlError::UnknownSetting("colour".into()).to_string(), "Unknown setting: colour");
    assert_eq!(set("themeMode", "dark"), Ok(()));
    assert_eq!(set("themeMode", "purple"), Err(CtlError::InvalidValue));
    assert_eq!(set("remoteEndpointUrl", "ftp://x"), Err(CtlError::InvalidValue));
    assert_eq!(set("remoteEndpointUrl", " http://example.test/hook "), Ok(()));
    assert_eq!(set("remoteEndpointUrl", ""), Ok(()));
    assert_eq!(set("webhookIntervalMs", "500"), Ok(()));
    assert_eq!(set("webhookIntervalMs", "-1"), Err(CtlError::InvalidValue));
    assert_eq!(set("bufferFrames", "100"), Err(CtlError::InvalidValue));
    assert_eq!(set("bufferFrames", "512"), Ok(()));
    assert_eq!(core.with(|c| c.state_snapshot().settings.buffer_frames).unwrap(), 512);
    assert!(em.notices.lock().unwrap().iter().any(|n| n.contains("Restart engine to apply")));
    assert_eq!(core.with(|c| c.state_snapshot().settings.audio_host).unwrap(), "default");
    assert_eq!(set("audioHost", ""), Err(CtlError::InvalidValue));
    assert_eq!(set("audioHost", "NoSuchHost"), Ok(())); // unknown hosts are kept and fall back to the default at use
    core.shutdown();

    let (core, _) = start(dir.path());
    let s = core.with(|c| c.state_snapshot().settings).unwrap();
    assert_eq!((s.grid_columns, s.theme_mode, s.webhook_interval_ms, s.buffer_frames), (10, ThemeMode::Dark, 500, 512));
    assert_eq!(s.audio_host, "NoSuchHost");
    core.shutdown();
}

#[test]
fn newer_database_starts_with_startup_error() {
    let dir = tempfile::tempdir().unwrap();
    let conn = rusqlite::Connection::open(dir.path().join("padvibe.db")).unwrap();
    conn.pragma_update(None, "user_version", 3).unwrap();
    drop(conn);
    let (core, _) = start(dir.path());
    let err = core.with(|c| c.state_snapshot().startup_error).unwrap().expect("a startup error");
    assert!(err.contains("newer"), "{err}");
    // The file is left untouched.
    let conn = rusqlite::Connection::open(dir.path().join("padvibe.db")).unwrap();
    assert_eq!(conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0)).unwrap(), 3);
    core.shutdown();
}

#[test]
fn restart_engine_swaps_the_engine_and_keeps_playing_later() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("tone.wav");
    write_wav(&wav);
    let (core, _) = start(&dir.path().join("data"));
    core.with(|c| c.assign_file(0, &wav)).unwrap().unwrap();
    core.restart_engine().unwrap();
    core.with(|c| c.play_pad(0)).unwrap().unwrap();
    // The new engine answers: the pad leaves `starting` (playing on the null device, never ended).
    wait("the new engine to confirm", || {
        core.with(|c| c.state_snapshot().banks[0].pads[0].state).unwrap() != padvibe_lib::snapshot::PadState::Starting
    });
    core.shutdown();
    assert!(core.with(|_| ()).is_err(), "commands after shutdown are refused");
}

fn keys(v: &Value, prefix: &str, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                let p = format!("{prefix}.{k}");
                out.insert(p.clone());
                keys(v, &p, out);
            }
        }
        Value::Array(a) => {
            if let Some(first) = a.first() {
                keys(first, &format!("{prefix}[]"), out);
            }
        }
        _ => {}
    }
}

#[test]
fn commands_over_mock_ipc() {
    let dir = tempfile::tempdir().unwrap();
    let (core, _) = start(dir.path());
    let app = mock_builder()
        .manage(core.clone())
        .invoke_handler(padvibe_lib::commands::handler())
        .build(mock_context(noop_assets()))
        .unwrap();
    let webview = WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
    let call = |cmd: &str, body: Value| {
        get_ipc_response(
            &webview,
            InvokeRequest {
                cmd: cmd.into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: body.into(),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .map(|b| b.deserialize::<Value>().unwrap())
    };

    // get_state matches the golden snapshot's shape.
    let got = call("get_state", json!({})).unwrap();
    let golden: Value = serde_json::from_str(include_str!("fixtures/state_snapshot.golden.json")).unwrap();
    // `midiDevices` and `audioDevices` are empty here: compare what is present.
    let (mut a, mut b) = (BTreeSet::new(), BTreeSet::new());
    keys(&got, "", &mut a);
    keys(&golden, "", &mut b);
    a.remove(".http.reason"); // the golden has `http` running; `timerSocket` carries the reason key
    assert!(a.is_subset(&b), "unexpected keys: {:?}", a.difference(&b).collect::<Vec<_>>());
    for k in [".banks[].pads[].filterType", ".settings.bufferFrames", ".startupError", ".http.kind"] {
        assert!(a.contains(k), "missing {k}");
    }
    assert_eq!(got["http"]["kind"], "unavailable", "the API server is not started by this shell");

    // Arguments arrive camelCase and decode into the Rust types.
    call("set_setting", json!({"key": "gridColumns", "value": "8"})).unwrap();
    call("set_pad_filter", json!({"i": 0, "filterType": "lowpass", "hz": 1000.0})).unwrap();
    call("set_pad_output", json!({"i": 0, "device": null, "channels": null})).unwrap();
    call("set_pad_shortcut", json!({"i": 0, "key": "q"})).unwrap();
    call("update_master_volume", json!({"volume": 0.5})).unwrap();
    call("add_pad", json!({"background": true})).unwrap();
    let fader = call("add_fader", json!({"name": "Music"})).unwrap();
    call("assign_pad_fader", json!({"i": 0, "fader": fader})).unwrap();
    call("update_fader_volume", json!({"idx": 0, "volume": 0.25})).unwrap();
    let s = call("get_state", json!({})).unwrap();
    assert_eq!(s["settings"]["gridColumns"], 8);
    assert_eq!(s["banks"][0]["pads"][0]["filterType"], "lowpass");
    assert_eq!(s["banks"][0]["pads"][0]["keyboardShortcut"], "Q"); // stored upper-case
    assert_eq!(s["banks"][0]["pads"].as_array().unwrap().len(), 21);
    assert_eq!(s["banks"][0]["pads"][0]["faderId"], fader);
    assert_eq!(s["masterVolume"], 0.5);

    // Errors are the controller's readable messages.
    assert_eq!(call("play_pad", json!({"i": 99})).unwrap_err(), json!("Invalid index"));
    assert_eq!(
        call("start_learn", json!({"target": {"target": "pad", "id": 0}})).unwrap_err(),
        json!("Connect a MIDI device in Settings → MIDI first")
    );
    assert_eq!(call("start_learn", json!({"target": {"target": "knob", "id": 0}})).unwrap_err(), json!("Unknown learn target: knob"));
    assert_eq!(call("set_setting", json!({"key": "nope", "value": "1"})).unwrap_err(), json!("Unknown setting: nope"));
    assert!(call("assign_file", json!({"i": 0, "path": "/no/such/file.wav"})).unwrap_err().as_str().unwrap().contains("not found"));
    assert_eq!(call("get_waveform", json!({"path": "/no/such/file.wav"})).unwrap_err(), json!("Could not read /no/such/file.wav"));
    core.shutdown();
}

#[test]
fn waveform_has_100_peaks() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("tone.wav");
    write_wav(&wav);
    let peaks = padvibe_lib::commands::waveform_peaks(&wav).unwrap();
    assert_eq!(peaks.len(), 100);
    assert!(peaks.iter().all(|p| (0.0..=1.0).contains(p)));
}

fn ipc(webview: &tauri::WebviewWindow<tauri::test::MockRuntime>, cmd: &str, body: Value) -> Result<Value, Value> {
    get_ipc_response(
        webview,
        InvokeRequest {
            cmd: cmd.into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            url: "tauri://localhost".parse().unwrap(),
            body: body.into(),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        },
    )
    .map(|b| b.deserialize::<Value>().unwrap())
}

#[test]
fn pad_feature_commands_over_mock_ipc() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("tone.wav");
    write_wav(&wav);
    let (core, _) = start(&dir.path().join("data"));
    let app = mock_builder()
        .manage(core.clone())
        .invoke_handler(padvibe_lib::commands::handler())
        .build(mock_context(noop_assets()))
        .unwrap();
    let webview = WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
    let call = |cmd: &str, body: Value| ipc(&webview, cmd, body);
    call("assign_file", json!({"i": 0, "path": wav.to_str().unwrap()})).unwrap();
    call("assign_file", json!({"i": 1, "path": wav.to_str().unwrap()})).unwrap();

    call("set_pad_play_mode", json!({"i": 0, "mode": "hold"})).unwrap();
    call("set_pad_fades", json!({"i": 0, "fadeInMs": 100, "fadeOutMs": 200})).unwrap();
    call("set_pad_choke", json!({"i": 0, "group": 3})).unwrap();
    call("set_pad_follow", json!({"i": 0, "on": true})).unwrap();
    call("set_pad_color", json!({"i": 0, "color": 0xFF112233u32})).unwrap();
    call("set_pad_trim", json!({"i": 0, "start": 0.1, "end": 0.9})).unwrap();
    call("set_pad_kind", json!({"i": 2, "kind": "stopAll"})).unwrap();
    let p = &call("get_state", json!({})).unwrap()["banks"][0]["pads"];
    assert_eq!(
        (&p[0]["playMode"], &p[0]["fadeInMs"], &p[0]["fadeOutMs"], &p[0]["chokeGroup"], &p[0]["followNext"]),
        (&json!("hold"), &json!(100), &json!(200), &json!(3), &json!(true))
    );
    assert_eq!((&p[0]["color"], &p[0]["trimStart"], &p[0]["trimEnd"]), (&json!(0xFF112233u32), &json!(0.1), &json!(0.9)));
    assert_eq!(p[2]["kind"], "stopAll");

    // Detected trim: the analysis runs outside the lock and the result is applied and returned.
    let t = call("detect_pad_trim", json!({"i": 1})).unwrap();
    assert!(t["start"].as_f64().unwrap() >= 0.0 && t["end"].as_f64().unwrap() > 0.9, "{t}");
    assert_eq!(call("get_state", json!({})).unwrap()["banks"][0]["pads"][1]["trimEnd"], t["end"]);
    assert_eq!(call("detect_pad_trim", json!({"i": 5})).unwrap_err(), json!("Invalid value"));

    call("move_pad", json!({"from": 0, "to": 5, "mode": "copy"})).unwrap();
    assert_eq!(call("get_state", json!({})).unwrap()["banks"][0]["pads"][5]["playMode"], "hold");
    assert!(call("move_pad", json!({"from": 0, "to": 5, "mode": "teleport"})).is_err());

    call("play_pad", json!({"i": 0})).unwrap();
    call("trigger_release", json!({"i": 0})).unwrap();
    call("trigger_release", json!({"i": 3})).unwrap(); // not hold: a no-op
    call("panic_stop", json!({})).unwrap();

    assert_eq!(call("prev_bank", json!({})).unwrap(), json!(false));
    call("add_bank", json!({"name": "B"})).unwrap();
    call("switch_tab", json!({"i": 0})).unwrap();
    assert_eq!(call("next_bank", json!({})).unwrap(), json!(true));
    assert_eq!(call("get_state", json!({})).unwrap()["activeBank"], 1);
    assert_eq!(call("next_bank", json!({})).unwrap(), json!(false));
    assert_eq!(call("set_pad_choke", json!({"i": 0, "group": 9})).unwrap_err(), json!("Invalid value"));
    core.shutdown();
}

#[test]
fn global_hotkeys_follow_the_setting_and_the_active_bank() {
    use padvibe_lib::hotkeys::wanted;
    let dir = tempfile::tempdir().unwrap();
    let (core, _) = start(dir.path());
    let snap = || core.with(|c| c.state_snapshot()).unwrap();
    core.with(|c| c.set_pad_shortcut(1, Some("w".into()))).unwrap().unwrap();
    assert!(wanted(&snap()).is_empty(), "off by default");
    core.with(|c| c.set_setting("globalHotkeys", "true")).unwrap().unwrap();
    let w = wanted(&snap());
    assert_eq!((w.len(), w[1].as_deref(), w[0].as_deref()), (snap().banks[0].pads.len(), Some("W"), None));
    core.with(|c| c.add_bank("B".into())).unwrap().unwrap();
    core.with(|c| c.switch_tab(1)).unwrap().unwrap();
    assert!(wanted(&snap()).iter().all(Option::is_none), "the other bank's keys");
    core.with(|c| c.set_setting("globalHotkeys", "false")).unwrap().unwrap();
    assert!(wanted(&snap()).is_empty());
    core.shutdown();
}

#[test]
fn menu_events_reach_the_ui() {
    use padvibe_lib::menu;
    use std::sync::Mutex;
    use tauri::Listener;
    let app = mock_builder().build(mock_context(noop_assets())).unwrap();
    let _main = WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
    let got = Arc::new(Mutex::new(Vec::<String>::new()));
    let g = got.clone();
    app.listen_any("menu", move |e| g.lock().unwrap().push(serde_json::from_str(e.payload()).unwrap()));
    for id in menu::UI_IDS.iter().chain(&[menu::NEXT_BANK, menu::PREV_BANK, "unknown"]) {
        menu::on_event(app.handle(), tauri::menu::MenuEvent { id: (*id).into() });
    }
    // Bank switching is handled in Rust (no core managed here: a no-op), never sent to the UI.
    assert_eq!(*got.lock().unwrap(), menu::UI_IDS.to_vec());
}
