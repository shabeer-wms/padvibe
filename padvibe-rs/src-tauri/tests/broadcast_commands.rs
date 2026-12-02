//! Broadcast commands through Tauri's mock IPC: camelCase arguments, readable errors, the
//! `broadcast` snapshot section against the golden keys, and `open_window`.

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;

use padvibe_lib::app::{boot, Core};
use padvibe_lib::audio::sink::{NullSinkFactory, SinkFactory};
use padvibe_lib::controller::{MemorySecrets, SecretStore};
use padvibe_lib::snapshot::{Emitter, RecordingEmitter};
use serde_json::{json, Value};
use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::{Manager, WebviewWindowBuilder};

const PASSWORD: &str = "pw-never-shown";

fn start(dir: &std::path::Path) -> Arc<Core> {
    let em = Arc::new(RecordingEmitter::default());
    let sink = Arc::new(NullSinkFactory::default()) as Arc<dyn SinkFactory>;
    let core = boot(dir, sink, em as Arc<dyn Emitter>, None).unwrap();
    core.with(|c| c.set_secret_store(Arc::new(MemorySecrets::default()) as Arc<dyn SecretStore>)).unwrap();
    core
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

/// A server that accepts one source login (any credentials) and hangs up.
fn accepting_server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        if let Ok((mut s, _)) = l.accept() {
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let _ = s.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
            let _ = s.read(&mut buf);
        }
    });
    port
}

fn profile(port: u16, id: Value) -> Value {
    json!({
        "id": id, "name": "Station", "kind": "icecast", "host": "127.0.0.1", "port": port, "mount": "/live",
        "user": "", "tls": false, "format": "mp3", "bitrate": 128, "sampleRate": 44100, "channels": 2,
        "nameTag": "PadVibe", "description": "", "genre": "", "public": false
    })
}

#[test]
fn broadcast_commands_over_mock_ipc() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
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

    assert!(call("list_input_devices", json!({})).unwrap().is_array());
    let input = json!({"id": null, "deviceName": "Desk", "channels": [2, null], "name": "Desk mic",
                       "mute": false, "toProgram": true, "monitor": false, "talkover": true});
    let iid = call("set_input", json!({ "input": input })).unwrap();
    call("set_input_volume", json!({"id": iid, "v": 0.5})).unwrap();
    call("set_program_volume", json!({"v": 0.8})).unwrap();
    call("set_pad_program", json!({"i": 0, "on": false, "volume": 0.4})).unwrap();
    call("set_setting", json!({"key": "duckDb", "value": "-18"})).unwrap();
    call("set_setting", json!({"key": "autoConnect", "value": "false"})).unwrap();

    let port = accepting_server();
    let pid = call("stream_profile_save", json!({"profile": profile(port, Value::Null), "password": PASSWORD})).unwrap();
    call("stream_profile_save", json!({"profile": profile(port, pid.clone()), "password": null})).unwrap();
    call("stream_set_title", json!({"text": "News"})).unwrap();

    let s = call("get_state", json!({})).unwrap();
    let b = &s["broadcast"];
    assert_eq!((&b["state"], &b["title"], &b["programVolume"], &b["duckDb"]), (&json!("idle"), &json!("News"), &json!(0.8), &json!(-18.0)));
    assert_eq!((&b["profiles"][0]["id"], &b["profiles"][0]["hasPassword"]), (&pid, &json!(true)));
    assert_eq!((&b["inputs"][0]["id"], &b["inputs"][0]["channels"], &b["inputs"][0]["volume"]), (&iid, &json!([2, null]), &json!(0.5)));
    assert_eq!(b["inputs"][0]["status"], "noSignal", "no such device on the null sink");
    let pad = &s["banks"][0]["pads"][0];
    assert_eq!((&pad["sendProgram"], &pad["programVolume"]), (&json!(false), &json!(0.4)));
    assert!(!s.to_string().contains(PASSWORD));

    // Every key matches the shared contract (the golden snapshot).
    let golden: Value = serde_json::from_str(include_str!("fixtures/state_snapshot.golden.json")).unwrap();
    let (mut got, mut want) = (BTreeSet::new(), BTreeSet::new());
    keys(&s["broadcast"], ".broadcast", &mut got);
    keys(&golden["broadcast"], ".broadcast", &mut want);
    assert_eq!(got, want);

    // Test connection: the stored password, a real handshake, no audio.
    let ok = call("stream_profile_test", json!({"profile": profile(port, pid.clone()), "password": null})).unwrap();
    assert!(ok.as_str().unwrap().starts_with("Connected to 127.0.0.1:"), "{ok}");
    assert_eq!(
        call("stream_profile_test", json!({"profile": profile(port, Value::Null), "password": null})).unwrap_err(),
        json!("Enter the password first")
    );
    let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let err = call("stream_profile_test", json!({"profile": profile(closed, Value::Null), "password": "x"})).unwrap_err();
    assert!(err.as_str().unwrap().contains("connect failed"), "{err}");
    let mut bad = profile(port, Value::Null);
    bad["bitrate"] = json!(100);
    assert!(call("stream_profile_test", json!({"profile": bad, "password": "x"})).unwrap_err().as_str().unwrap().contains("bitrate"));

    // Test results are in the broadcast log (never the password); the log clears.
    let s = call("get_state", json!({})).unwrap();
    let log = s["broadcast"]["log"].as_array().unwrap().clone();
    assert!(log.iter().any(|e| e["level"] == "info" && e["msg"].as_str().unwrap().contains("Connected to 127.0.0.1:")), "{log:?}");
    assert!(log.iter().any(|e| e["level"] == "error" && e["msg"].as_str().unwrap().contains("connect failed")), "{log:?}");
    assert!(!s.to_string().contains(PASSWORD));
    call("broadcast_log_clear", json!({})).unwrap();
    assert_eq!(call("get_state", json!({})).unwrap()["broadcast"]["log"], json!([]));

    assert_eq!(call("stream_go_live", json!({"id": 999})).unwrap_err(), json!("Invalid index"));
    call("stream_stop", json!({})).unwrap();
    call("stream_profile_delete", json!({"id": pid})).unwrap();
    call("remove_input", json!({"id": iid})).unwrap();
    assert_eq!(call("remove_input", json!({"id": iid})).unwrap_err(), json!("Invalid index"));

    call("open_window", json!({"name": "broadcast"})).unwrap();
    call("open_window", json!({"name": "broadcast"})).unwrap(); // already open: focused
    call("open_window", json!({"name": "decks"})).unwrap();
    assert!(app.get_webview_window("broadcast").is_some() && app.get_webview_window("decks").is_some());
    assert_eq!(call("open_window", json!({"name": "nope"})).unwrap_err(), json!("Unknown window: nope"));
    core.shutdown();
}
