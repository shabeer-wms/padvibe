//! The local HTTP API (9696), the timer socket (9697) and the webhook, against `app::boot` on a
//! null audio device. Routes go through `tower::ServiceExt::oneshot`; the server tests bind real
//! loopback ports.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::{to_bytes, Body};
use axum::http::{Method, Request, StatusCode};
use futures_util::StreamExt;
use padvibe_lib::api;
use padvibe_lib::app::{boot, Core};
use padvibe_lib::audio::sink::{NullSinkFactory, SinkFactory};
use padvibe_lib::snapshot::{Emitter, PadState, RecordingEmitter};
use serde_json::{json, Value};
use tower::ServiceExt;

fn start(dir: &Path) -> Arc<Core> {
    let sink = Arc::new(NullSinkFactory::default()) as Arc<dyn SinkFactory>;
    boot(dir, sink, Arc::new(RecordingEmitter::default()) as Arc<dyn Emitter>, None).unwrap()
}

fn write_wav(path: &Path) {
    let spec = hound::WavSpec { channels: 2, sample_rate: 48000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..48000 * 4 {
        w.write_sample(1000i16).unwrap();
    }
    w.finalize().unwrap();
}

fn wait(what: &str, cond: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !cond() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Reply {
    status: StatusCode,
    cors: Option<String>,
    content_type: Option<String>,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("not JSON ({e}): {}", self.body))
    }
}

async fn call(core: &Arc<Core>, method: Method, uri: &str, body: Option<Value>) -> Reply {
    let mut req = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(v) => {
            req = req.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let res = api::http::router(core.clone()).oneshot(req.body(body).unwrap()).await.unwrap();
    let header = |n: &str| res.headers().get(n).map(|v| v.to_str().unwrap().to_string());
    let (status, cors, content_type) = (res.status(), header("access-control-allow-origin"), header("content-type"));
    let bytes = to_bytes(res.into_body(), 1 << 20).await.unwrap();
    Reply { status, cors, content_type, body: String::from_utf8(bytes.to_vec()).unwrap() }
}

async fn get(core: &Arc<Core>, uri: &str) -> Reply {
    call(core, Method::GET, uri, None).await
}

fn key_set(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
    k.sort();
    k
}

#[tokio::test]
async fn state_shape_matches_spec_and_skips_background_pads() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    core.with(|c| c.add_pad(true)).unwrap(); // pad 20, background
    let r = get(&core, "/state").await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.content_type.as_deref().unwrap().starts_with("application/json"));
    let v = r.json();
    assert_eq!(key_set(&v), ["global", "pads"]);
    let g = &v["global"];
    assert_eq!(
        key_set(g),
        [
            "active_group",
            "audio_device",
            "estimated_completion_timestamp",
            "formatted_remaining_timer",
            "master_volume",
            "master_volume_levels",
            "midi_device",
            "remaining_timer_seconds",
        ]
    );
    assert_eq!(g["active_group"], json!({"index": 0, "id": "default", "name": "Default"}));
    assert_eq!(key_set(&g["master_volume_levels"]), ["left", "right"]);
    assert_eq!(key_set(&g["audio_device"]), ["id", "name"]);
    assert_eq!(g["master_volume"], 1.0);
    assert_eq!(g["formatted_remaining_timer"], "00:00");
    let ts = g["estimated_completion_timestamp"].as_str().unwrap();
    assert!(!ts.ends_with('Z') && ts.contains('T'), "local ISO 8601 without Z: {ts}");
    assert!(chrono::NaiveDateTime::parse_from_str(ts, "%Y-%m-%dT%H:%M:%S%.f").is_ok(), "{ts}");

    let pads = v["pads"].as_array().unwrap();
    assert_eq!(pads.len(), 20, "the background pad is excluded");
    assert_eq!(
        pads[0],
        json!({
            "id": 0, "name": "Pad 1", "color": pads[0]["color"], "file_path": null, "keyboard_shortcut": pads[0]["keyboard_shortcut"],
            "settings": {"is_looping": false},
            "playback": {"state": "empty", "position_seconds": 0.0, "duration_seconds": 0.0, "progress_percent": 0.0}
        })
    );
}

#[tokio::test]
async fn play_and_stop_routes_reach_the_pad() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    let wav = dir.path().join("tone.wav");
    write_wav(&wav);
    core.with(|c| c.assign_file(0, &wav)).unwrap().unwrap();
    std::thread::sleep(Duration::from_millis(150)); // past the startup switch guard
    assert_eq!(get(&core, "/play/0").await.body, "OK");
    assert_ne!(core.with(|c| c.pad_state(0).unwrap()).unwrap(), PadState::Stopped, "the play reached the controller");
    let p = &get(&core, "/state").await.json()["pads"][0];
    assert!(p["file_path"].as_str().unwrap().ends_with("tone.wav"));
    assert_eq!(get(&core, "/stop/0").await.body, "OK");
    let c = core.clone();
    wait("stopped", move || c.with(|c| c.pad_state(0).unwrap()).unwrap() == PadState::Stopped);
    core.shutdown();
}

/// Pad states and durations come from the engine; feed them in directly so this does not depend
/// on audio timing.
#[tokio::test]
async fn state_json_maps_pad_states_and_progress() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    let (mut s, t, l) = core.with(|c| (c.state_snapshot(), c.transport_snapshot(), c.levels())).unwrap();
    let pads = &mut s.banks[0].pads;
    pads[0].path = Some("/a.wav".into());
    (pads[0].state, pads[0].position_seconds, pads[0].duration_seconds) = (PadState::Paused, 1.0, 4.0);
    pads[1].path = Some("/b.wav".into());
    pads[1].state = PadState::Starting;
    pads[2].path = Some("/c.wav".into());
    (pads[2].state, pads[2].duration_seconds) = (PadState::Playing, 2.0);
    pads[3].path = Some("/d.wav".into());
    pads[3].state = PadState::Stopped;
    pads[4].is_background = true;
    let v = api::http::state_json(&s, &t, &l, chrono::Local::now());
    let pb = |i: usize| v["pads"][i]["playback"].clone();
    assert_eq!(pb(0), json!({"state": "paused", "position_seconds": 1.0, "duration_seconds": 4.0, "progress_percent": 0.25}));
    assert_eq!(pb(1)["state"], "playing", "a start not yet confirmed reports playing");
    assert_eq!(pb(2)["state"], "playing");
    assert_eq!(pb(3)["state"], "stopped");
    assert_eq!(v["pads"][4]["id"], 5, "background pad 4 skipped, ids stay bank indexes");
    assert_eq!(v["pads"].as_array().unwrap().len(), 19);
}

#[tokio::test]
async fn every_endpoint_returns_ok_text_and_cors_star() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    core.with(|c| c.add_fader("Music".into())).unwrap().unwrap();
    core.with(|c| c.add_bank("Two".into())).unwrap().unwrap();
    core.with(|c| c.switch_tab(0)).unwrap().unwrap(); // add_bank shows the new bank
    std::thread::sleep(std::time::Duration::from_millis(150)); // past the switch guard
    for uri in [
        "/play/1",
        "/stop/1",
        "/stop_all",
        "/volume/master/0.5",
        "/volume/pad/0/0.25",
        "/volume/fader/0/0.75",
        "/seek/0/0.5",
        "/groups/1/switch",
        "/midi/refresh",
    ] {
        let r = get(&core, uri).await;
        assert_eq!((r.status, r.body.as_str()), (StatusCode::OK, "OK"), "{uri}");
        assert_eq!(r.cors.as_deref(), Some("*"), "{uri}");
    }
    let s = core.with(|c| c.state_snapshot()).unwrap();
    assert_eq!(s.master_volume, 0.5);
    assert_eq!(s.faders[0].volume, 0.75);
    assert_eq!(s.banks[0].pads[0].volume, 0.25);
    assert_eq!(s.active_bank, 1);
    for uri in ["/state", "/levels", "/timer", "/groups", "/faders", "/audio/devices", "/midi/devices", "/broadcast"] {
        let r = get(&core, uri).await;
        assert_eq!(r.status, StatusCode::OK, "{uri}");
        assert_eq!(r.cors.as_deref(), Some("*"), "{uri}");
        r.json();
    }
}

#[tokio::test]
async fn options_preflight_answered() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    for uri in ["/state", "/broadcast/live", "/nowhere"] {
        let res = api::http::router(core.clone())
            .oneshot(Request::builder().method(Method::OPTIONS).uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{uri}");
        let h = res.headers();
        assert_eq!(h["access-control-allow-origin"], "*");
        assert_eq!(h["access-control-allow-methods"], "GET, POST, PUT, DELETE, OPTIONS");
        assert_eq!(h["access-control-allow-headers"], "Origin, Content-Type");
    }
    assert_eq!(get(&core, "/nowhere").await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn bad_indexes_return_400_invalid_index() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    for uri in [
        "/play/99",
        "/play/-1",
        "/play/abc",
        "/play/99999999999999999999",
        "/stop/99",
        "/groups/9/switch",
        "/groups/-1/switch",
        "/volume/fader/9/0.5",
        "/volume/pad/99/0.5",
        "/seek/99/0.5",
    ] {
        let r = get(&core, uri).await;
        assert_eq!((r.status, r.body.as_str()), (StatusCode::BAD_REQUEST, "Invalid index"), "{uri}");
        assert_eq!(r.cors.as_deref(), Some("*"));
    }
}

#[tokio::test]
async fn volumes_and_seek_clamp_0_to_1_and_nan_is_400() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    assert_eq!(get(&core, "/volume/master/-0.5").await.body, "OK");
    assert_eq!(core.with(|c| c.state_snapshot().master_volume).unwrap(), 0.0);
    assert_eq!(get(&core, "/volume/pad/0/7").await.body, "OK");
    assert_eq!(core.with(|c| c.state_snapshot().banks[0].pads[0].volume).unwrap(), 1.0);
    for uri in ["/volume/master/NaN", "/volume/master/inf", "/volume/master/1e309", "/volume/master/x", "/volume/pad/0/NaN", "/seek/0/inf"] {
        let r = get(&core, uri).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{uri}");
    }
    assert_eq!(get(&core, "/volume/master/NaN").await.body, "Invalid value");
}

#[tokio::test]
async fn lists_and_shapes() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    core.with(|c| c.add_fader("Music".into())).unwrap().unwrap();
    let c = core.clone();
    wait("devices", move || !c.with(|c| c.state_snapshot().audio_devices.is_empty()).unwrap());

    assert_eq!(get(&core, "/groups").await.json(), json!([{"id": "default", "name": "Default", "pad_count": 20}]));
    let f = get(&core, "/faders").await.json();
    assert_eq!(key_set(&f[0]), ["id", "midiCc", "name", "volume"]);
    assert_eq!(key_set(&get(&core, "/levels").await.json()), ["peak_l", "peak_r", "rms_l", "rms_r"]);
    let t = get(&core, "/timer").await.json();
    assert_eq!(key_set(&t), ["estimated_completion_timestamp", "formatted_remaining_timer", "remaining_seconds"]);
    assert_eq!(t["formatted_remaining_timer"], "00:00");

    let devs = get(&core, "/audio/devices").await.json();
    assert_eq!(key_set(&devs[0]), ["id", "is_default", "is_selected", "name"]);
    let id = devs[0]["id"].as_i64().unwrap();
    assert_eq!(get(&core, &format!("/audio/devices/{id}/select")).await.body, "OK");
    assert_eq!(get(&core, "/audio/devices/9999/select").await.status, StatusCode::NOT_FOUND);
    assert_eq!(get(&core, "/audio/devices/abc/select").await.status, StatusCode::BAD_REQUEST);

    assert_eq!(get(&core, "/midi/devices").await.json(), json!([]));
    let long = "%C3%A9".repeat(700); // 4 KB of encoded unicode
    for name in ["Nope", "Caf%C3%A9%20Keys", long.as_str()] {
        let r = get(&core, &format!("/midi/devices/{name}/connect")).await;
        assert_eq!((r.status, r.body.as_str()), (StatusCode::NOT_FOUND, "Device not found"));
    }
}

#[tokio::test]
async fn overlay_page_is_served() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    let r = get(&core, "/overlay/timer?size=64").await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.content_type.as_deref().unwrap().starts_with("text/html"));
    assert_eq!(r.body, api::overlay::overlay_html());
}

#[tokio::test]
async fn broadcast_routes() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    let b = get(&core, "/broadcast").await.json();
    assert_eq!(b["state"], "idle");
    assert!(b.get("profiles").is_some() && b.get("title").is_some());

    let r = call(&core, Method::POST, "/broadcast/title", Some(json!({"text": "Morning show"}))).await;
    assert_eq!((r.status, r.body.as_str()), (StatusCode::OK, "OK"));
    assert_eq!(get(&core, "/broadcast").await.json()["title"], "Morning show");

    let r = call(&core, Method::POST, "/broadcast/live", Some(json!({"profileId": 999}))).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(!r.body.is_empty() && r.body != "OK");
    assert!(call(&core, Method::POST, "/broadcast/live", Some(json!({}))).await.status.is_client_error());

    let r = call(&core, Method::POST, "/broadcast/stop", None).await;
    assert_eq!((r.status, r.body.as_str()), (StatusCode::OK, "OK"));
    assert_eq!(get(&core, "/broadcast").await.json()["state"], "idle");
}

// ---- real servers ----

fn http_get(addr: SocketAddr, path: &str) -> String {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out
}

fn loopback() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

#[test]
fn servers_start_report_running_and_serve() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    let ports = api::start(core.clone(), loopback(), loopback()).unwrap();
    let s = serde_json::to_value(core.with(|c| c.state_snapshot()).unwrap()).unwrap();
    assert_eq!(s["http"], json!({"kind": "running"}));
    assert_eq!(s["timerSocket"], json!({"kind": "running"}));

    let reply = http_get(ports.http.unwrap(), "/state");
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    assert!(reply.contains("\"global\""));

    let ws = ports.timer.unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let frame = rt.block_on(async move {
        let tcp = tokio::net::TcpStream::connect(ws).await.unwrap();
        let (mut c, _) = tokio_tungstenite::client_async(format!("ws://{ws}/"), tcp).await.unwrap();
        c.next().await.unwrap().unwrap().into_text().unwrap().to_string()
    });
    let v: Value = serde_json::from_str(&frame).unwrap();
    assert_eq!(v, json!({"remaining_seconds": 0.0, "formatted": "00:00"}));

    core.shutdown(); // stops the servers too
    assert!(TcpStream::connect(ports.http.unwrap()).is_err(), "HTTP port released on shutdown");
}

#[test]
fn port_in_use_sets_unavailable_and_app_keeps_running() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let ports = api::start(core.clone(), taken.local_addr().unwrap(), loopback()).unwrap();
    assert!(ports.http.is_none());
    assert!(ports.timer.is_some());
    let s = serde_json::to_value(core.with(|c| c.state_snapshot()).unwrap()).unwrap();
    assert_eq!(s["http"], json!({"kind": "unavailable", "reason": "port in use"}));
    assert_eq!(s["timerSocket"], json!({"kind": "running"}));
    assert_eq!(core.with(|c| c.play_pad(0)).unwrap(), Ok(()));
    core.shutdown();
}

#[test]
fn webhook_posts_state_from_the_settings() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    let hook = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/hook", hook.local_addr().unwrap());
    core.with(|c| c.set_setting("webhookIntervalMs", "100")).unwrap().unwrap();
    core.with(|c| c.set_setting("remoteEndpointUrl", &url)).unwrap().unwrap();
    let _ports = api::start(core.clone(), loopback(), loopback()).unwrap();

    let (mut s, _) = hook.accept().unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut buf = vec![0u8; 64 * 1024];
    let mut got = String::new();
    while !got.contains("\"pads\"") {
        let n = s.read(&mut buf).unwrap();
        assert!(n > 0, "connection closed early: {got}");
        got.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    assert!(got.starts_with("POST /hook HTTP/1.1"), "{got}");
    assert!(got.to_ascii_lowercase().contains("content-type: application/json"));
    assert!(got.contains("\"global\""));
    core.shutdown();
}
