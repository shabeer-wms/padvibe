//! Decks: load/play/pause/cue/seek, gains and routing, playlists, auto-next and crossfade,
//! settings and the deck commands over mock IPC. Null audio devices, real engine.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use padvibe_lib::app::boot;
use padvibe_lib::audio::engine::{Engine, EngineHandle, EngineSettings};
use padvibe_lib::audio::sink::{NullSinkFactory, SinkFactory};
use padvibe_lib::clock::{Clock, ManualClock};
use padvibe_lib::controller::{deck_gain, Controller, CtlError};
use padvibe_lib::snapshot::{Emitter, RecordingEmitter};
use padvibe_lib::storage::Storage;
use serde_json::{json, Value};
use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::WebviewWindowBuilder;

const DEV: &str = "Main";
const PHONES: &str = "Phones";
const RATE: u32 = 48000;
const SAMPLE: f32 = 0.25;
/// 10 ms per pump.
const BLOCK: usize = 480;

struct Rig {
    sink: Arc<NullSinkFactory>,
    engine: EngineHandle,
    ctl: Controller,
    em: Arc<RecordingEmitter>,
    dir: tempfile::TempDir,
}

fn write_wav(path: &Path, seconds: f32) {
    let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..(seconds * RATE as f32) as usize {
        w.write_sample(SAMPLE).unwrap();
    }
    w.finalize().unwrap();
}

/// `settings` are seeded into the database first (e.g. the broadcast agent's cue keys).
fn rig_with(settings: &[(&str, &str)]) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    for (name, s) in [("a.wav", 0.3), ("b.wav", 0.3), ("long.wav", 3.0)] {
        write_wav(&dir.path().join(name), s);
    }
    {
        let (storage, _) = Storage::open(&dir.path().join("db")).unwrap();
        for (k, v) in settings {
            storage.set_setting(k, v).unwrap();
        }
    }
    let (storage, _) = Storage::open(&dir.path().join("db")).unwrap();
    let sink = Arc::new(NullSinkFactory::new(&[(DEV, RATE, 2), (PHONES, RATE, 4)]));
    let engine = Engine::start(sink.clone() as Arc<dyn SinkFactory>, EngineSettings::default()).unwrap();
    let em = Arc::new(RecordingEmitter::default());
    let clock = Arc::new(ManualClock::default());
    let ctl = Controller::new(storage, engine.clone(), engine.events(), em.clone() as Arc<dyn Emitter>, clock as Arc<dyn Clock>)
        .unwrap();
    Rig { sink, engine, ctl, em, dir }
}

fn rig() -> Rig {
    rig_with(&[])
}

impl Rig {
    fn p(&self, name: &str) -> String {
        self.dir.path().join(name).to_string_lossy().into_owned()
    }

    /// Pumps `frames` per step on every device and ticks until `cond` holds (2 s).
    fn until(&mut self, what: &str, frames: usize, cond: impl Fn(&Rig) -> bool) {
        let end = Instant::now() + Duration::from_secs(2);
        loop {
            self.sink.pump(DEV, frames);
            self.sink.pump(PHONES, frames);
            self.ctl.tick();
            if cond(self) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn deck(&self, d: usize) -> Value {
        serde_json::to_value(self.ctl.decks_view()).unwrap()["decks"][d].clone()
    }

    fn playing(&self, d: usize) -> bool {
        self.deck(d)["playing"] == true && self.engine.snapshot().voices.iter().any(|v| Some(v.path.as_str()) == self.deck(d)["path"].as_str())
    }

    fn play(&mut self, d: usize) {
        self.ctl.deck_play(d).unwrap();
        self.until("deck plays", 0, |r| r.playing(d));
    }

    /// Settles volume glides, then returns the last main-output frame (left).
    fn out(&mut self) -> f32 {
        std::thread::sleep(Duration::from_millis(20));
        let mut last = 0.0;
        for _ in 0..20 {
            self.ctl.tick();
            last = self.sink.pump(DEV, BLOCK)[2 * BLOCK - 2];
        }
        last
    }
}

fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-3, "{a} != {b}");
}

#[test]
fn deck_gain_is_tapered_and_equal_power() {
    close(deck_gain(1.0, 0.0, 0, 2), 1.0);
    close(deck_gain(1.0, 0.0, 1, 2), 0.0);
    close(deck_gain(1.0, 1.0, 0, 2), 0.0);
    close(deck_gain(1.0, 1.0, 1, 2), 1.0);
    let half = std::f32::consts::FRAC_1_SQRT_2;
    close(deck_gain(1.0, 0.5, 0, 2), half);
    close(deck_gain(1.0, 0.5, 1, 2), half);
    for x in [0.1, 0.3, 0.7] {
        let (a, b) = (deck_gain(1.0, x, 0, 2), deck_gain(1.0, x, 1, 2));
        close(a * a + b * b, 1.0); // constant power
    }
    close(deck_gain(0.5, 0.0, 0, 2), 0.125); // p^3
    close(deck_gain(1.0, 1.0, 2, 4), 1.0); // decks 3 and 4 are not on the crossfader
    close(deck_gain(1.0, 1.0, 0, 1), 1.0); // nor is a lone deck
}

#[test]
fn load_play_pause_cue_seek() {
    let mut r = rig();
    let long = r.p("long.wav");
    assert_eq!(r.ctl.deck_load(9, &long), Err(CtlError::InvalidIndex));
    assert_eq!(r.ctl.deck_load(0, &r.p("x.txt")), Err(CtlError::UnsupportedFile("x.txt".into())));
    assert_eq!(r.ctl.deck_load(0, &r.p("gone.wav")), Err(CtlError::MissingFile("gone.wav".into())));
    r.ctl.deck_load(0, &long).unwrap();
    let d = r.deck(0);
    assert_eq!(d["title"], "long");
    assert!((d["durationS"].as_f64().unwrap() - 3.0).abs() < 1e-6, "duration from the header before playing");
    assert_eq!(d["playing"], false);

    r.play(0);
    assert_eq!(r.ctl.deck_load(0, &long), Err(CtlError::DeckPlaying(1)));
    assert_eq!(CtlError::DeckPlaying(1).to_string(), "Deck 1 is playing: pause it first");
    r.until("position moves", BLOCK, |r| r.deck(0)["positionS"].as_f64().unwrap() > 0.1);

    r.ctl.deck_pause(0).unwrap();
    r.until("voice gone", 0, |r| r.engine.snapshot().voices.is_empty());
    let d = r.deck(0);
    assert_eq!(d["playing"], false);
    let at = d["positionS"].as_f64().unwrap();
    assert!(at > 0.1, "pause keeps the position, got {at}");

    // Paused: cue sets the cue point at the position.
    r.ctl.deck_cue(0).unwrap();
    assert_eq!(r.deck(0)["cueS"], json!(at));

    // Seek while paused stores the position; play starts there.
    r.ctl.deck_seek(0, 2.0).unwrap();
    assert_eq!(r.deck(0)["positionS"], 2.0);
    r.ctl.deck_seek(0, 99.0).unwrap();
    assert_eq!(r.deck(0)["positionS"], 3.0, "clamped to the track");
    r.ctl.deck_seek(0, 2.0).unwrap();
    r.play(0);
    r.until("plays from 2 s", BLOCK, |r| r.deck(0)["positionS"].as_f64().unwrap() > 2.0);

    // Playing: cue jumps back to the cue point and pauses.
    r.ctl.deck_cue(0).unwrap();
    let d = r.deck(0);
    assert_eq!(d["playing"], false);
    assert_eq!(d["positionS"], json!(at));
    r.until("stopped", 0, |r| r.engine.snapshot().voices.is_empty());
    r.ctl.tick();
    assert_eq!(r.deck(0)["positionS"], json!(at), "the stop does not move the cue position");
    assert_eq!(r.ctl.deck_seek(0, f64::NAN), Err(CtlError::InvalidValue));
}

#[test]
fn crossfader_volume_and_routing_reach_the_outputs() {
    let mut r = rig_with(&[("cueDevice", PHONES), ("cueChannels", "[2,3]")]);
    let long = r.p("long.wav");
    r.engine.select_device(Some(DEV.into()));
    r.ctl.deck_load(0, &long).unwrap();
    r.ctl.deck_crossfader(0.0).unwrap();
    r.play(0);
    close(r.out(), SAMPLE.tanh());

    r.ctl.deck_volume(0, 0.5).unwrap();
    close(r.out(), (SAMPLE * 0.125).tanh());
    r.ctl.deck_volume(0, 1.0).unwrap();
    r.ctl.deck_crossfader(0.5).unwrap();
    close(r.out(), (SAMPLE * std::f32::consts::FRAC_1_SQRT_2).tanh());
    r.ctl.deck_crossfader(1.0).unwrap();
    close(r.out(), 0.0);
    assert_eq!(r.ctl.deck_crossfader(f64::INFINITY), Err(CtlError::InvalidValue));
    r.ctl.deck_crossfader(0.0).unwrap();

    // Program: decks go to air by default, at the deck gain.
    let mut tap = loop {
        if let Some((tap, _)) = r.engine.program_tap() {
            break tap;
        }
        r.until("tap ready", BLOCK, |_| true);
    };
    let mut newest = |r: &mut Rig| {
        r.out();
        let mut last = f32::NAN;
        while let (Ok(l), Ok(_)) = (tap.pop(), tap.pop()) {
            last = l;
        }
        last
    };
    close(newest(&mut r), SAMPLE.tanh());
    r.ctl.deck_routing(0, false, false).unwrap();
    close(newest(&mut r), 0.0);
    assert_eq!(r.deck(0)["toProgram"], false);

    // Cue: a copy on the cue device's channels 2 and 3.
    r.ctl.deck_routing(0, true, true).unwrap();
    r.until("phones play", BLOCK, |r| r.sink.pump(PHONES, BLOCK).get(2).is_some_and(|v| *v != 0.0));
    let b = r.sink.pump(PHONES, BLOCK);
    assert_eq!(b[0], 0.0);
    assert!(b[2] != 0.0 && b[3] != 0.0);
    assert_eq!(r.deck(0)["toCue"], true);
}

#[test]
fn playlists_crud_validate_and_persist() {
    let mut r = rig();
    let (a, b, long) = (r.p("a.wav"), r.p("b.wav"), r.p("long.wav"));
    assert_eq!(r.ctl.playlist_create("  "), Err(CtlError::EmptyName));
    let id = r.ctl.playlist_create(" Morning ").unwrap();
    assert_eq!(r.ctl.playlist_add(id, &[a.clone(), r.p("nope.wav")]), Err(CtlError::MissingFile("nope.wav".into())));
    assert_eq!(r.ctl.playlist_add(id + 7, &[a.clone()]), Err(CtlError::InvalidIndex));
    r.ctl.playlist_add(id, &[a.clone(), b.clone()]).unwrap();
    r.ctl.playlist_add(id, &[long.clone()]).unwrap();
    r.ctl.playlist_move(id, 2, 0).unwrap();
    assert_eq!(r.ctl.playlist_move(id, 0, 3), Err(CtlError::InvalidIndex));
    let v = serde_json::to_value(r.ctl.decks_view()).unwrap();
    let titles: Vec<&str> = v["playlists"][0]["items"].as_array().unwrap().iter().map(|i| i["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["long", "a", "b"]);
    assert_eq!(v["playlists"][0]["name"], "Morning");
    let a_id = v["playlists"][0]["items"][1]["id"].as_i64().unwrap();
    r.ctl.playlist_remove(id, a_id).unwrap();
    assert_eq!(r.ctl.playlist_remove(id, a_id), Err(CtlError::InvalidIndex));
    assert_eq!(r.ctl.deck_set_playlist(0, Some(id + 7)), Err(CtlError::InvalidIndex));
    r.ctl.deck_set_playlist(1, Some(id)).unwrap();
    assert_eq!(r.deck(1)["playlistId"], id);

    let before = serde_json::to_value(r.ctl.decks_view()).unwrap()["playlists"].clone();
    drop(r.ctl);
    let (storage, _) = Storage::open(&r.dir.path().join("db")).unwrap();
    let after = serde_json::to_value(storage.load_playlists().unwrap()).unwrap();
    assert_eq!(before, after);
    assert_eq!(after[0]["items"].as_array().unwrap().len(), 2);
}

#[test]
fn auto_next_starts_the_next_item_at_the_end() {
    let mut r = rig();
    let (a, b) = (r.p("a.wav"), r.p("b.wav"));
    let id = r.ctl.playlist_create("List").unwrap();
    r.ctl.playlist_add(id, &[a.clone(), b.clone()]).unwrap();
    r.ctl.deck_set_playlist(0, Some(id)).unwrap();
    r.ctl.deck_load(0, &a).unwrap();

    // Off (default): the deck stops at the end.
    r.play(0);
    r.until("a ends", BLOCK, |r| r.deck(0)["playing"] == false);
    assert_eq!(r.deck(0)["path"], json!(a));
    assert_eq!(r.deck(0)["positionS"], 0.0);

    r.ctl.set_setting("deckAutoNext", "true").unwrap();
    r.play(0);
    assert_eq!(r.ctl.last_started_title(), Some("a"));
    r.until("b follows", BLOCK, |r| r.deck(0)["path"] == json!(b) && r.playing(0));
    assert_eq!(r.ctl.last_started_title(), Some("b"));
    r.until("b ends, end of list", BLOCK, |r| r.deck(0)["playing"] == false);
    assert_eq!(r.deck(0)["path"], json!(b));
}

#[test]
fn auto_next_crossfades_fade_ms_before_the_end() {
    let mut r = rig_with(&[("deckAutoNext", "true"), ("deckFadeMs", "150")]);
    let (a, b) = (r.p("a.wav"), r.p("b.wav"));
    let id = r.ctl.playlist_create("List").unwrap();
    r.ctl.playlist_add(id, &[a.clone(), b.clone()]).unwrap();
    r.ctl.deck_set_playlist(0, Some(id)).unwrap();
    r.ctl.deck_load(0, &a).unwrap();
    r.play(0);
    r.until("b starts", BLOCK, |r| r.deck(0)["path"] == json!(b));
    // The switch happens while `a` still sounds: it fades out under `b`.
    let a_pos = r.engine.snapshot().voices.iter().find(|v| v.path == a).map(|v| v.position_s);
    assert!(a_pos.is_some_and(|p| p < 0.3 && p >= 0.3 - 0.15 - 0.02), "a at {a_pos:?} when b started");
    r.until("both sound", 0, |r| r.engine.snapshot().voices.len() == 2);
    r.until("a faded out", BLOCK, |r| r.engine.snapshot().voices.iter().all(|v| v.path == b));
    assert!(r.playing(0));
    assert_eq!(r.deck(0)["title"], "b");
}

#[test]
fn deck_settings_validate_persist_and_emit_deck_state() {
    let mut r = rig();
    let v = r.ctl.decks_view();
    assert_eq!((v.count, v.auto_next, v.fade_ms), (2, false, 0));
    assert_eq!(r.ctl.set_setting("deckCount", "5"), Err(CtlError::InvalidValue));
    assert_eq!(r.ctl.set_setting("deckAutoNext", "yes"), Err(CtlError::InvalidValue));
    r.ctl.set_setting("deckCount", "4").unwrap();
    r.ctl.set_setting("deckFadeMs", "20000").unwrap();
    r.ctl.set_setting("deckAutoNext", "true").unwrap();
    let v = r.ctl.decks_view();
    assert_eq!((v.count, v.decks.len(), v.auto_next, v.fade_ms), (4, 4, true, 10_000));
    assert_eq!(r.ctl.state_snapshot().decks.count, 4);
    r.ctl.tick();
    let sent = r.em.decks.lock().unwrap().last().cloned().expect("deckState after a change");
    assert_eq!(sent.count, 4);

    drop(r.ctl);
    let (storage, _) = Storage::open(&r.dir.path().join("db")).unwrap();
    assert_eq!(storage.get_setting("deckCount").unwrap().as_deref(), Some("4"));
    assert_eq!(storage.get_setting("deckFadeMs").unwrap().as_deref(), Some("10000"));
    assert_eq!(storage.get_setting("deckAutoNext").unwrap().as_deref(), Some("true"));
}

#[test]
fn deck_voices_stay_out_of_the_pad_timer() {
    let mut r = rig();
    let long = r.p("long.wav");
    r.ctl.deck_load(0, &long).unwrap();
    r.play(0);
    r.until("position", BLOCK, |r| r.deck(0)["positionS"].as_f64().unwrap() > 0.0);
    assert_eq!(r.ctl.transport_snapshot().remaining_seconds, 0.0);
}

#[test]
fn deck_commands_over_mock_ipc() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("song.wav");
    write_wav(&wav, 0.5);
    let wav = wav.to_string_lossy().into_owned();
    let em = Arc::new(RecordingEmitter::default());
    let sink = Arc::new(NullSinkFactory::default()) as Arc<dyn SinkFactory>;
    let core = boot(&dir.path().join("data"), sink, em as Arc<dyn Emitter>, None).unwrap();
    let app = mock_builder()
        .manage(core.clone())
        .invoke_handler(padvibe_lib::commands::handler())
        .build(mock_context(noop_assets()))
        .unwrap();
    let webview = WebviewWindowBuilder::new(&app, "decks", Default::default()).build().unwrap();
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

    let id = call("playlist_create", json!({"name": "Show"})).unwrap();
    assert!(id.as_i64().is_some());
    call("playlist_add", json!({"id": id, "paths": [wav, wav]})).unwrap();
    call("playlist_move", json!({"id": id, "from": 1, "to": 0})).unwrap();
    let state = call("get_state", json!({})).unwrap();
    let item = state["decks"]["playlists"][0]["items"][0]["id"].clone();
    call("playlist_remove", json!({"id": id, "itemId": item})).unwrap();
    call("deck_set_playlist", json!({"deck": 1, "playlistId": id})).unwrap();
    call("deck_set_playlist", json!({"deck": 1, "playlistId": null})).unwrap();
    call("deck_load", json!({"deck": 0, "path": wav})).unwrap();
    call("deck_volume", json!({"deck": 0, "v": 0.8})).unwrap();
    call("deck_routing", json!({"deck": 0, "toProgram": false, "toCue": true})).unwrap();
    call("deck_crossfader", json!({"v": 0.25})).unwrap();
    call("deck_seek", json!({"deck": 0, "seconds": 0.1})).unwrap();
    call("deck_cue", json!({"deck": 0})).unwrap();
    call("deck_play", json!({"deck": 0})).unwrap();
    call("deck_pause", json!({"deck": 0})).unwrap();
    call("set_setting", json!({"key": "deckFadeMs", "value": "2500"})).unwrap();
    call("set_setting", json!({"key": "deckAutoNext", "value": "true"})).unwrap();
    let err = call("deck_load", json!({"deck": 7, "path": wav})).unwrap_err();
    assert_eq!(err, json!("Invalid index"));

    let k = &call("get_state", json!({})).unwrap()["decks"];
    assert_eq!(k["playlists"][0]["items"].as_array().unwrap().len(), 1);
    assert_eq!(k["decks"][1]["playlistId"], Value::Null);
    let d = &k["decks"][0];
    assert_eq!((d["title"].as_str(), d["volume"].as_f64(), d["cueS"].as_f64()), (Some("song"), Some(0.8), Some(0.1)));
    assert_eq!((d["toProgram"].as_bool(), d["toCue"].as_bool()), (Some(false), Some(true)));
    assert_eq!((k["crossfader"].as_f64(), k["fadeMs"].as_u64(), k["autoNext"].as_bool()), (Some(0.25), Some(2500), Some(true)));
    core.shutdown();
}
