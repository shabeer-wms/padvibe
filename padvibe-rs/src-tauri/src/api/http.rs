//! The v1 PadVibe HTTP API (port 9696): every route GET, `OK` text on success, CORS `*`.
//! Plus the broadcast routes (`/broadcast`, POST `/broadcast/{live,stop,title}`).
//! Handlers hold the controller lock only for the controller call and never across an `.await`.

use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::http::header::{ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Local};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::app::Core;
use crate::controller::{Controller, CtlError, CtlResult};
use crate::snapshot::{LevelsSnapshot, PadState, StateSnapshot, TransportSnapshot};

type Shared = State<Arc<Core>>;

pub fn router(core: Arc<Core>) -> Router {
    Router::new()
        .route("/state", get(state))
        .route("/levels", get(levels))
        .route("/timer", get(timer))
        .route("/overlay/timer", get(|| async { Html(super::overlay::overlay_html()) }))
        .route("/play/{i}", get(|s: Shared, Path(i): Path<String>| async move { pad_call(&s, &i, Controller::play_pad) }))
        .route("/stop/{i}", get(|s: Shared, Path(i): Path<String>| async move { pad_call(&s, &i, Controller::stop_pad) }))
        .route("/stop_all", get(|s: Shared| async move { reply(s.with(|c| Ok(c.stop_pads()))) }))
        .route("/volume/master/{v}", get(master_volume))
        .route("/volume/pad/{i}/{v}", get(|s: Shared, Path(p): Path<(String, String)>| async move { pad_value(&s, p, Controller::update_pad_volume) }))
        .route("/volume/fader/{i}/{v}", get(|s: Shared, Path(p): Path<(String, String)>| async move { pad_value(&s, p, Controller::update_fader_volume) }))
        .route("/seek/{i}/{v}", get(|s: Shared, Path(p): Path<(String, String)>| async move { pad_value(&s, p, Controller::seek_pad) }))
        .route("/groups", get(groups))
        .route("/groups/{i}/switch", get(|s: Shared, Path(i): Path<String>| async move { pad_call(&s, &i, Controller::switch_tab) }))
        .route("/faders", get(|s: Shared| async move { snapshot_json(&s, |s| json!(s.faders)) }))
        .route("/audio/devices", get(audio_devices))
        .route("/audio/devices/{id}/select", get(select_audio_device))
        .route("/midi/devices", get(midi_devices))
        .route("/midi/devices/{name}/connect", get(midi_connect))
        .route("/midi/refresh", get(|s: Shared| async move { reply(s.with(|c| Ok(c.midi_refresh()))) }))
        .route("/broadcast", get(|s: Shared| async move { match s.with(|c| c.broadcast_view()) { Ok(b) => Json(b).into_response(), Err(e) => unavailable(e) } }))
        .route("/broadcast/live", post(broadcast_live))
        .route("/broadcast/stop", post(|s: Shared| async move { reply(s.with(|c| Ok(c.stream_stop()))) }))
        .route("/broadcast/title", post(|s: Shared, Json(b): Json<TitleBody>| async move { reply(s.with(|c| Ok(c.stream_set_title(&b.text)))) }))
        .layer(middleware::from_fn(cors))
        .with_state(core)
}

/// v1 headers on every response; OPTIONS (any path) is answered here without routing.
async fn cors(req: Request, next: Next) -> Response {
    let mut res = if req.method() == Method::OPTIONS { StatusCode::OK.into_response() } else { next.run(req).await };
    let h = res.headers_mut();
    h.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, PUT, DELETE, OPTIONS"));
    h.insert(ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("Origin, Content-Type"));
    res
}

// ---- replies ----

fn bad(msg: &str) -> Response {
    (StatusCode::BAD_REQUEST, msg.to_string()).into_response()
}

fn unavailable(e: String) -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, e).into_response()
}

/// `OK`, or the controller's message as a 400 (`Invalid index`, `Invalid value`, ...).
fn reply(r: Result<CtlResult, String>) -> Response {
    match r {
        Ok(Ok(())) => "OK".into_response(),
        Ok(Err(e)) => bad(&e.to_string()),
        Err(e) => unavailable(e),
    }
}

fn snapshot_json(core: &Core, f: impl FnOnce(&StateSnapshot) -> Value) -> Response {
    match core.with(|c| c.state_snapshot()) {
        Ok(s) => Json(f(&s)).into_response(),
        Err(e) => unavailable(e),
    }
}

/// Parsed as i64 then range-checked, so `-1` and 20-digit numbers are `Invalid index`, not a panic.
fn index(s: &str) -> Result<usize, Response> {
    s.parse::<i64>().ok().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(&CtlError::InvalidIndex.to_string()))
}

/// The controller rejects non-finite values and clamps to 0..=1.
fn value(s: &str) -> Result<f64, Response> {
    s.parse::<f64>().map_err(|_| bad(&CtlError::InvalidValue.to_string()))
}

fn pad_call(core: &Core, i: &str, f: fn(&mut Controller, usize) -> CtlResult) -> Response {
    match index(i) {
        Ok(i) => reply(core.with(|c| f(c, i))),
        Err(r) => r,
    }
}

fn pad_value(core: &Core, (i, v): (String, String), f: fn(&mut Controller, usize, f64) -> CtlResult) -> Response {
    match (index(&i), value(&v)) {
        (Ok(i), Ok(v)) => reply(core.with(|c| f(c, i, v))),
        (Err(r), _) | (_, Err(r)) => r,
    }
}

// ---- handlers ----

async fn state(State(core): Shared) -> Response {
    match core.with(|c| (c.state_snapshot(), c.transport_snapshot(), c.levels())) {
        Ok((s, t, l)) => Json(state_json(&s, &t, &l, Local::now())).into_response(),
        Err(e) => unavailable(e),
    }
}

async fn levels(State(core): Shared) -> Response {
    match core.with(|c| c.levels()) {
        Ok(l) => Json(json!({"rms_l": l.rms_l, "rms_r": l.rms_r, "peak_l": l.peak_l, "peak_r": l.peak_r})).into_response(),
        Err(e) => unavailable(e),
    }
}

async fn timer(State(core): Shared) -> Response {
    match core.with(|c| c.transport_snapshot()) {
        Ok(t) => Json(json!({
            "remaining_seconds": t.remaining_seconds,
            "formatted_remaining_timer": t.formatted_remaining,
            "estimated_completion_timestamp": completion(Local::now(), t.remaining_seconds),
        }))
        .into_response(),
        Err(e) => unavailable(e),
    }
}

async fn master_volume(State(core): Shared, Path(v): Path<String>) -> Response {
    match value(&v) {
        Ok(v) => reply(core.with(|c| c.update_master_volume(v))),
        Err(r) => r,
    }
}

async fn groups(State(core): Shared) -> Response {
    snapshot_json(&core, |s| {
        s.banks.iter().map(|b| json!({"id": b.id, "name": b.name, "pad_count": b.pads.len()})).collect()
    })
}

async fn audio_devices(State(core): Shared) -> Response {
    snapshot_json(&core, |s| {
        s.audio_devices
            .iter()
            .map(|d| json!({"id": d.id, "name": d.name, "is_default": d.is_default, "is_selected": d.is_selected}))
            .collect()
    })
}

async fn select_audio_device(State(core): Shared, Path(id): Path<String>) -> Response {
    let Ok(id) = id.parse::<i64>() else { return bad("Invalid ID") };
    let found = core.with(|c| {
        let name = c.state_snapshot().audio_devices.into_iter().find(|d| d.id == id).map(|d| d.name);
        name.map(|n| c.select_global_device(Some(n))).is_some()
    });
    match found {
        Ok(true) => "OK".into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, "Device not found").into_response(),
        Err(e) => unavailable(e),
    }
}

async fn midi_devices(State(core): Shared) -> Response {
    snapshot_json(&core, |s| {
        s.midi_devices.iter().map(|d| json!({"name": d.name, "id": d.name, "type": "native", "connected": d.connected})).collect()
    })
}

/// `name` arrives percent-decoded.
async fn midi_connect(State(core): Shared, Path(name): Path<String>) -> Response {
    let found = core.with(|c| {
        let known = c.state_snapshot().midi_devices.iter().any(|d| d.name == name);
        if known {
            c.midi_connect(name);
        }
        known
    });
    match found {
        Ok(true) => "OK".into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, "Device not found").into_response(),
        Err(e) => unavailable(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LiveBody {
    profile_id: i64,
}

#[derive(Deserialize)]
struct TitleBody {
    text: String,
}

/// Off the async workers: reading the stream password can wait on the OS keychain.
async fn broadcast_live(State(core): Shared, Json(b): Json<LiveBody>) -> Response {
    match tokio::task::spawn_blocking(move || core.with(|c| c.stream_go_live(b.profile_id))).await {
        Ok(r) => reply(r),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

// ---- /state ----

/// Local ISO 8601 without a zone, like Dart's `toIso8601String`.
fn completion(now: DateTime<Local>, remaining: f64) -> String {
    let end = now + chrono::Duration::milliseconds((remaining * 1000.0) as i64);
    end.format("%Y-%m-%dT%H:%M:%S%.6f").to_string()
}

/// The v1 `/state` (also the webhook body): the active bank's pads without background pads,
/// `id` is the pad's index in the bank.
pub fn state_json(s: &StateSnapshot, t: &TransportSnapshot, l: &LevelsSnapshot, now: DateTime<Local>) -> Value {
    let bank = &s.banks[s.active_bank];
    let device = s.audio_devices.iter().find(|d| d.is_selected);
    let pads: Vec<Value> = bank
        .pads
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.is_background)
        .map(|(i, p)| {
            let state = match p.state {
                PadState::Empty => "empty",
                PadState::Stopped => "stopped",
                PadState::Starting | PadState::Playing => "playing",
                PadState::Paused => "paused",
            };
            let (pos, dur) = (p.position_seconds, p.duration_seconds);
            json!({
                "id": i,
                "name": p.name,
                "color": p.color,
                "file_path": p.path,
                "keyboard_shortcut": p.keyboard_shortcut,
                "settings": {"is_looping": p.is_looping},
                "playback": {
                    "state": state,
                    "position_seconds": pos,
                    "duration_seconds": dur,
                    "progress_percent": if dur > 0.0 { pos / dur } else { 0.0 },
                },
            })
        })
        .collect();
    json!({
        "global": {
            "remaining_timer_seconds": t.remaining_seconds,
            "formatted_remaining_timer": t.formatted_remaining,
            "estimated_completion_timestamp": completion(now, t.remaining_seconds),
            "master_volume_levels": {"left": l.rms_l, "right": l.rms_r},
            "master_volume": s.master_volume,
            "active_group": {"index": s.active_bank, "id": bank.id, "name": bank.name},
            "audio_device": {"id": device.map(|d| d.id), "name": device.map(|d| &d.name)},
            "midi_device": s.midi_devices.iter().find(|d| d.connected).map(|d| &d.name),
        },
        "pads": pads,
    })
}
