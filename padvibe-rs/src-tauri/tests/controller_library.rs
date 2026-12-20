#[path = "fixtures/make_v1_fixture.rs"]
mod make_v1_fixture;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use padvibe_lib::audio::engine::{Engine, EngineHandle, EngineSettings};
use padvibe_lib::audio::sink::{NullSinkFactory, SinkFactory};
use padvibe_lib::clock::{Clock, ManualClock};
use padvibe_lib::controller::{Controller, CtlError};
use padvibe_lib::model::{Fader, FilterType, Pad, PadGroup, Settings};
use padvibe_lib::snapshot::{Emitter, PadState, RecordingEmitter, StateSnapshot};
use padvibe_lib::storage::library::Library;
use padvibe_lib::storage::Storage;

const DEV: &str = "Null Output";
const DEV2: &str = "Second";
const RATE: u32 = 48000;
const TIMEOUT: Duration = Duration::from_secs(2);
const SAMPLE: f32 = 0.25;
const UNICODE: &str = "ünï cødé 🎵 a b.wav";
const UPGRADE_NOTICE: &str = "Per-pad audio devices were reset; choose them again in Pad settings";

struct Rig {
    sink: Arc<NullSinkFactory>,
    engine: EngineHandle,
    ctl: Controller,
    em: Arc<RecordingEmitter>,
    clock: Arc<ManualClock>,
    dir: tempfile::TempDir,
}

fn write_wav(path: &Path, frames: usize) {
    let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..frames {
        w.write_sample(SAMPLE).unwrap();
    }
    w.finalize().unwrap();
}

/// `<dir>/src` holds a.wav, b.wav, c.wav and the unicode file (2 s each); the library is
/// `<dir>/lib`; `seed` may fill the database before the controller opens it.
fn rig_with(seed: impl FnOnce(&Path, &Storage)) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    for name in ["a.wav", "b.wav", "c.wav", UNICODE] {
        write_wav(&src.join(name), 2 * RATE as usize);
    }
    {
        let (storage, _) = Storage::open(&dir.path().join("db")).unwrap();
        seed(dir.path(), &storage);
    }
    let (storage, _) = Storage::open(&dir.path().join("db")).unwrap();
    let sink = Arc::new(NullSinkFactory::new(&[(DEV, RATE, 2), (DEV2, RATE, 2)]));
    let engine = Engine::start(sink.clone() as Arc<dyn SinkFactory>, EngineSettings::default()).unwrap();
    let em = Arc::new(RecordingEmitter::default());
    let clock = Arc::new(ManualClock::default());
    let mut ctl =
        Controller::new(storage, engine.clone(), engine.events(), em.clone() as Arc<dyn Emitter>, clock.clone() as Arc<dyn Clock>)
            .unwrap();
    ctl.set_library(Library::new(dir.path().join("lib")));
    Rig { sink, engine, ctl, em, clock, dir }
}

fn rig() -> Rig {
    rig_with(|_, _| {})
}

impl Rig {
    fn src(&self, name: &str) -> PathBuf {
        self.dir.path().join("src").join(name)
    }

    fn lib(&self, name: &str) -> PathBuf {
        self.dir.path().join("lib").join(name)
    }

    fn until(&mut self, what: &str, cond: impl Fn(&Rig) -> bool) {
        let end = Instant::now() + TIMEOUT;
        loop {
            self.sink.pump(DEV, 0);
            self.sink.pump(DEV2, 0);
            self.ctl.tick();
            if cond(self) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn snap(&self) -> StateSnapshot {
        self.ctl.state_snapshot()
    }

    fn pad(&self, i: usize) -> padvibe_lib::snapshot::PadView {
        let s = self.snap();
        s.banks[s.active_bank].pads[i].clone()
    }

    fn path(&self, i: usize) -> Option<String> {
        self.pad(i).path
    }

    fn state(&self, i: usize) -> PadState {
        self.ctl.pad_state(i).unwrap()
    }

    fn play_until_playing(&mut self, i: usize) {
        self.ctl.play_pad(i).unwrap();
        self.until("playing", |r| r.state(i) == PadState::Playing);
    }

    fn reopen(&self) -> (Vec<PadGroup>, Vec<Fader>, Settings) {
        let (s, _) = Storage::open(&self.dir.path().join("db")).unwrap();
        (s.load_groups().unwrap(), s.load_faders().unwrap(), s.load_settings().unwrap())
    }

    fn saved_pad(&self, bank: usize, i: usize) -> Pad {
        self.reopen().0[bank].pads[i].clone()
    }

    fn notices(&self) -> Vec<String> {
        self.em.notices.lock().unwrap().clone()
    }

    fn ms(&mut self, n: u64) {
        self.clock.advance(Duration::from_millis(n));
        self.ctl.tick();
    }

    fn assign(&mut self, i: usize, name: &str) {
        let p = self.src(name);
        self.ctl.assign_file(i, &p).unwrap();
    }
}

/// Last frame (left, right) of `frames` pumped on `dev`, before the bus `tanh`.
fn last_frame(r: &Rig, dev: &str, frames: usize) -> (f32, f32) {
    let mut last = Vec::new();
    let mut left = frames;
    while left > 0 {
        let n = left.min(256);
        last = r.sink.pump(dev, n);
        left -= n;
    }
    if last.is_empty() {
        return (0.0, 0.0);
    }
    (last[last.len() - 2].atanh(), last[last.len() - 1].atanh())
}

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() < tol, "{a} != {b} (±{tol})");
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// ---- library ----

#[test]
fn assign_rejects_unsupported_extension() {
    let mut r = rig();
    for name in ["notes.txt", "song.m4a", "noext"] {
        let p = r.dir.path().join(name);
        std::fs::write(&p, b"x").unwrap();
        let e = r.ctl.assign_file(0, &p).unwrap_err();
        assert_eq!(e, CtlError::UnsupportedFile(name.into()));
        assert_eq!(e.to_string(), format!("Unsupported file type: {name}"));
    }
    assert_eq!(r.path(0), None);
    // Extensions match case-insensitively.
    std::fs::copy(r.src("a.wav"), r.src("LOUD.WAV")).unwrap();
    r.assign(0, "LOUD.WAV");
    assert_eq!(r.path(0), Some(s(&r.lib("LOUD.WAV"))));
    assert_eq!(r.ctl.assign_file(1, &r.src("gone.wav")), Err(CtlError::MissingFile("gone.wav".into())));
    assert_eq!(r.ctl.assign_file(99, &r.src("a.wav")), Err(CtlError::InvalidIndex));
}

#[test]
fn assign_replaces_and_deletes_old_library_copy_only_if_unreferenced() {
    let mut r = rig();
    r.assign(0, "a.wav");
    let a = r.lib("a.wav");
    assert_eq!(r.path(0), Some(s(&a)));
    assert!(a.is_file() && r.src("a.wav").is_file());
    // A file already in the library is used in place.
    r.ctl.assign_file(1, &a).unwrap();
    assert_eq!(r.path(1), Some(s(&a)));
    assert_eq!(std::fs::read_dir(r.dir.path().join("lib")).unwrap().count(), 1);

    r.assign(0, "b.wav");
    assert!(a.is_file(), "pad 1 still uses it");
    r.assign(1, "c.wav");
    assert!(!a.exists(), "the last reference went");
    assert!(r.src("a.wav").is_file(), "originals are never deleted");
    assert_eq!(r.saved_pad(0, 0).path, Some(s(&r.lib("b.wav"))));
    assert_eq!(r.saved_pad(0, 1).path, Some(s(&r.lib("c.wav"))));
}

#[test]
fn clear_pad_removes_library_copy_when_last_reference() {
    let mut r = rig();
    r.assign(0, "a.wav");
    r.ctl.rename_pad(0, "Intro".into()).unwrap();
    r.ctl.set_pad_looping(0, true).unwrap();
    r.play_until_playing(0);
    r.ctl.clear_pad(0).unwrap();
    assert_eq!(r.state(0), PadState::Empty);
    let p = r.pad(0);
    assert_eq!((p.name.as_str(), p.path, p.is_looping), ("Intro", None, false));
    assert!(!r.lib("a.wav").exists());
    r.until("voice gone", |r| r.engine.snapshot().voices.is_empty());
    let saved = r.saved_pad(0, 0);
    assert_eq!((saved.name.as_str(), saved.path), ("Intro", None));
    assert_eq!(r.ctl.clear_pad(20), Err(CtlError::InvalidIndex));
}

#[test]
fn unicode_and_space_paths_assign_and_play() {
    let mut r = rig();
    r.assign(0, UNICODE);
    assert_eq!(r.path(0), Some(s(&r.lib(UNICODE))));
    assert!(r.lib(UNICODE).is_file());
    r.play_until_playing(0);
    assert_eq!(r.saved_pad(0, 0).path, Some(s(&r.lib(UNICODE))));
}

#[test]
fn sanitize_relocates_missing_by_basename_or_clears() {
    let mut r = rig_with(|dir, st| {
        let lib = dir.join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        write_wav(&lib.join("moved.wav"), 4800);
        let mut pads: Vec<Pad> = (1..=20).map(Pad::empty).collect();
        pads[0].path = Some(s(&dir.join("gone").join("moved.wav")));
        pads[1].path = Some(s(&dir.join("gone").join("nothing.wav")));
        pads[2].path = Some(s(&dir.join("src").join("a.wav")));
        pads[3].path = Some(s(&lib.join("moved.wav")));
        st.save_group(&PadGroup { id: "default".into(), name: "Default".into(), pads }, 0).unwrap();
        let mut pads2: Vec<Pad> = (1..=20).map(Pad::empty).collect();
        pads2[0].path = Some(s(&dir.join("gone").join("other.wav")));
        st.save_group(&PadGroup { id: "g2".into(), name: "Two".into(), pads: pads2 }, 1).unwrap();
    });
    // `set_library` sanitized the loaded bank.
    let moved = s(&r.lib("moved.wav"));
    assert_eq!(r.path(0), Some(moved.clone()));
    assert_eq!(r.path(1), None);
    assert_eq!(r.path(2), Some(s(&r.lib("a.wav"))), "copied into the library");
    assert!(r.src("a.wav").is_file());
    assert_eq!(r.path(3), Some(moved.clone()));
    let saved = r.reopen().0;
    assert_eq!(saved[0].pads[0].path, Some(moved));
    assert_eq!(saved[0].pads[1].path, None);
    assert_eq!(saved[0].pads[2].path, Some(s(&r.lib("a.wav"))));
    // Other banks wait for their tab switch.
    assert!(saved[1].pads[0].path.is_some());
    r.ctl.switch_tab(1).unwrap();
    assert_eq!(r.path(0), None);
    assert_eq!(r.saved_pad(1, 0).path, None);
}

#[test]
fn preload_decodes_every_bank_in_the_background_without_playing() {
    let one = 2 * RATE as usize * 4; // a 2 s mono clip
    let mut r = rig();
    r.assign(0, "a.wav"); // assigning preloads
    r.until("a.wav cached", |r| r.engine.cache_bytes() == one);
    r.ctl.add_bank("Two".into()).unwrap();
    r.ctl.switch_tab(1).unwrap();
    r.assign(0, "b.wav");
    r.until("b.wav cached", |r| r.engine.cache_bytes() == 2 * one);
    // A file of another bank (dropped from the cache here) comes back on the next preload.
    r.engine.unload(&r.lib("a.wav").to_string_lossy());
    r.until("a.wav evicted", |r| r.engine.cache_bytes() == one);
    r.ctl.preload_all();
    r.until("a.wav cached again", |r| r.engine.cache_bytes() == 2 * one);
    assert!(r.engine.snapshot().voices.is_empty(), "preloading plays nothing");
    assert!(r.notices().is_empty());
}

// ---- pads ----

#[test]
fn add_pad_appends_empty_pad_and_persists() {
    let mut r = rig();
    assert_eq!(r.ctl.add_pad(false), 20);
    let p = r.pad(20);
    assert_eq!((p.name.as_str(), p.path, p.state, p.is_background), ("Pad 21", None, PadState::Empty, false));
    assert_eq!(r.ctl.add_pad(true), 21);
    let p = r.pad(21);
    assert_eq!((p.name.as_str(), p.is_background), ("Pad 22", true));
    let saved = r.reopen().0;
    assert_eq!(saved[0].pads.len(), 22);
    assert_eq!((saved[0].pads[20].name.as_str(), saved[0].pads[20].is_background), ("Pad 21", false));
    assert_eq!((saved[0].pads[21].name.as_str(), saved[0].pads[21].is_background), ("Pad 22", true));
    r.ctl.tick();
    assert_eq!(r.em.states.lock().unwrap().last().unwrap().banks[0].pads.len(), 22);
    // The background rules apply: it plays but stays out of the master timer.
    r.assign(21, "a.wav");
    r.play_until_playing(21);
    let t = r.ctl.transport_snapshot();
    assert_eq!((t.active_voices, t.remaining_seconds), (1, 0.0));
}

#[test]
fn remove_pad_shifts_later_pads_and_cleans_library() {
    let mut r = rig();
    r.assign(1, "a.wav");
    r.assign(2, "b.wav");
    r.ctl.update_pad_volume(5, 0.1).unwrap();
    r.ms(10);
    r.ctl.update_pad_volume(5, 0.2).unwrap(); // pending in the throttle
    r.play_until_playing(1);
    r.ctl.remove_pad(1).unwrap();
    assert_eq!(r.path(1), Some(s(&r.lib("b.wav"))));
    assert_eq!(r.pad(1).name, "b");
    assert_eq!(r.pad(4).volume, 0.2);
    assert!(!r.lib("a.wav").exists());
    r.until("voice gone", |r| r.engine.snapshot().voices.is_empty());
    let saved = r.reopen().0;
    assert_eq!(saved[0].pads.len(), 19);
    assert_eq!(saved[0].pads[1].name, "b");
    assert_eq!(saved[0].pads[4].volume, 0.2);
    // The old throttle entry for index 5 must not write pad 5's slot with stale data later.
    r.ms(300);
    assert_eq!(r.saved_pad(0, 5).name, "Pad 7");
    assert_eq!(r.saved_pad(0, 5).volume, 1.0);
    assert_eq!(r.ctl.remove_pad(19), Err(CtlError::InvalidIndex));
}

#[test]
fn last_pad_cannot_be_removed() {
    let mut r = rig();
    for _ in 0..19 {
        r.ctl.remove_pad(0).unwrap();
    }
    assert_eq!(r.ctl.remove_pad(0), Err(CtlError::LastPad));
    assert_eq!(r.snap().banks[0].pads.len(), 1);
    assert_eq!(r.pad(0).name, "Pad 20");
}

#[test]
fn shortcut_unique_per_bank_only() {
    let mut r = rig();
    r.ctl.set_pad_shortcut(0, Some("r".into())).unwrap();
    assert_eq!(r.pad(0).keyboard_shortcut.as_deref(), Some("R"));
    let e = r.ctl.set_pad_shortcut(1, Some("R".into())).unwrap_err();
    assert_eq!(e.to_string(), "Key R is already used by Pad 1");
    assert_eq!(r.ctl.set_pad_shortcut(1, Some("r".into())), Err(e));
    r.ctl.set_pad_shortcut(0, Some("r".into())).unwrap(); // the same pad again is fine
    assert_eq!(r.saved_pad(0, 0).keyboard_shortcut.as_deref(), Some("R"));

    r.ctl.add_bank("Two".into()).unwrap();
    r.ctl.set_pad_shortcut(0, Some("r".into())).unwrap();
    r.ctl.switch_tab(0).unwrap();
    r.ctl.set_pad_shortcut(0, None).unwrap();
    r.ctl.set_pad_shortcut(1, Some("R".into())).unwrap();
    assert_eq!(r.saved_pad(0, 0).keyboard_shortcut, None);
    assert_eq!(r.saved_pad(0, 1).keyboard_shortcut.as_deref(), Some("R"));
}

#[test]
fn pad_setters_persist_and_apply() {
    let mut r = rig();
    r.ctl.rename_pad(0, "Applause 👏".into()).unwrap();
    r.ctl.set_pad_looping(0, true).unwrap();
    r.ctl.set_pad_background(0, true).unwrap();
    r.ctl.set_pad_midi(0, Some(10060)).unwrap();
    r.ctl.set_pad_filter(0, FilterType::LowPass, 800.0).unwrap();
    let p = r.saved_pad(0, 0);
    assert_eq!(p.name, "Applause 👏");
    assert!(p.is_looping && p.is_background);
    assert_eq!(p.midi_note, Some(10060));
    assert_eq!((p.filter_type, p.filter_frequency), (FilterType::LowPass, 800.0));
    r.ctl.set_pad_midi(0, None).unwrap();
    assert_eq!(r.saved_pad(0, 0).midi_note, None);
    for hz in [f64::NAN, f64::INFINITY, 19.9, 20000.1, -1.0] {
        assert_eq!(r.ctl.set_pad_filter(0, FilterType::HighPass, hz), Err(CtlError::InvalidValue));
    }
    r.ctl.set_pad_filter(0, FilterType::HighPass, 20.0).unwrap();
    r.ctl.set_pad_filter(0, FilterType::None, 20000.0).unwrap();
}

#[test]
fn looping_set_while_playing_applies_live() {
    let mut r = rig();
    r.assign(0, "a.wav");
    r.play_until_playing(0);
    r.ctl.set_pad_looping(0, true).unwrap();
    r.until("voice loops", |r| r.engine.snapshot().voices.first().is_some_and(|v| v.looping));
}

#[test]
fn bad_indexes_are_errors_not_panics() {
    let mut r = rig();
    let a = r.src("a.wav");
    for i in [20, usize::MAX] {
        assert_eq!(r.ctl.assign_file(i, &a), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.clear_pad(i), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.rename_pad(i, "x".into()), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.set_pad_looping(i, true), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.set_pad_background(i, true), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.set_pad_shortcut(i, Some("A".into())), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.set_pad_midi(i, Some(1)), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.set_pad_output(i, None, None), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.set_pad_filter(i, FilterType::LowPass, 500.0), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.assign_pad_fader(i, None), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.remove_pad(i), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.update_fader_volume(i, 0.5), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.rename_bank(i, "x".into()), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.delete_bank(i), Err(CtlError::LastBank));
    }
    r.ctl.add_bank("Two".into()).unwrap();
    assert_eq!(r.ctl.delete_bank(2), Err(CtlError::InvalidIndex));
    for id in ["nope", ""] {
        assert_eq!(r.ctl.rename_fader(id, "x".into()), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.delete_fader(id), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.set_fader_midi(id, Some(7)), Err(CtlError::InvalidIndex));
        assert_eq!(r.ctl.assign_pad_fader(0, Some(id.into())), Err(CtlError::InvalidIndex));
    }
}

// ---- faders ----

#[test]
fn add_rename_and_midi_map_a_fader() {
    let mut r = rig();
    let id = r.ctl.add_fader("Music".into()).unwrap();
    assert!(id.parse::<u128>().is_ok(), "epoch-ms id, got {id}");
    let other = r.ctl.add_fader("Fx".into()).unwrap();
    assert_ne!(id, other);
    r.ctl.rename_fader(&id, "Músic".into()).unwrap();
    r.ctl.set_fader_midi(&id, Some(7)).unwrap();
    let f = &r.reopen().1[0];
    assert_eq!((f.id.as_str(), f.name.as_str(), f.volume, f.midi_cc), (id.as_str(), "Músic", 1.0, Some(7)));
    assert_eq!(r.snap().faders[0].midi_cc, Some(7));
    r.ctl.set_fader_midi(&id, None).unwrap();
    assert_eq!(r.reopen().1[0].midi_cc, None);
}

#[test]
fn fader_move_overwrites_linked_pads_in_all_banks_and_persists() {
    let mut r = rig();
    let id = r.ctl.add_fader("Music".into()).unwrap();
    r.ctl.add_bank("Two".into()).unwrap();
    r.ctl.assign_pad_fader(0, Some(id.clone())).unwrap();
    r.ctl.switch_tab(0).unwrap();
    r.ms(200);
    r.assign(2, "a.wav");
    r.ctl.assign_pad_fader(2, Some(id.clone())).unwrap();
    r.play_until_playing(2);
    let before = last_frame(&r, DEV, 4800).0;
    close(before as f64, SAMPLE as f64, 1e-3);

    r.ctl.update_fader_volume(0, 0.5).unwrap();
    let s = r.snap();
    assert_eq!((s.faders[0].volume, s.banks[0].pads[2].volume, s.banks[1].pads[0].volume), (0.5, 0.5, 0.5));
    assert_eq!(s.banks[0].pads[3].volume, 1.0, "unlinked pads keep theirs");
    // Applied live through the position -> gain taper (0.5^3).
    let end = Instant::now() + TIMEOUT;
    loop {
        std::thread::sleep(Duration::from_millis(1));
        if (last_frame(&r, DEV, 256).0 as f64 / SAMPLE as f64 - 0.125).abs() < 1e-3 {
            break;
        }
        assert!(Instant::now() < end, "live gain never reached 0.125");
    }
    let (groups, faders, _) = r.reopen();
    assert_eq!((faders[0].volume, groups[0].pads[2].volume, groups[1].pads[0].volume), (0.5, 0.5, 0.5));

    // Throttled like pad volumes: the final value lands on a later tick.
    r.ms(10);
    r.ctl.update_fader_volume(0, 0.4).unwrap();
    let (groups, faders, _) = r.reopen();
    assert_eq!((faders[0].volume, groups[1].pads[0].volume), (0.5, 0.5));
    r.ms(300);
    let (groups, faders, _) = r.reopen();
    assert_eq!((faders[0].volume, groups[0].pads[2].volume, groups[1].pads[0].volume), (0.4, 0.4, 0.4));

    r.ms(10);
    r.ctl.update_fader_volume(0, 0.3).unwrap();
    r.ctl.flush_pending();
    assert_eq!(r.reopen().1[0].volume, 0.3);
    assert_eq!(r.ctl.update_fader_volume(0, f64::NAN), Err(CtlError::InvalidValue));
    r.ctl.update_fader_volume(0, 7.0).unwrap();
    assert_eq!(r.snap().faders[0].volume, 1.0);
}

#[test]
fn delete_fader_unlinks_but_keeps_volume() {
    let mut r = rig();
    let id = r.ctl.add_fader("Music".into()).unwrap();
    r.ctl.assign_pad_fader(0, Some(id.clone())).unwrap();
    r.ctl.update_fader_volume(0, 0.6).unwrap();
    r.ctl.delete_fader(&id).unwrap();
    let p = r.pad(0);
    assert_eq!((p.fader_id, p.volume), (None, 0.6));
    assert!(r.snap().faders.is_empty());
    let (groups, faders, _) = r.reopen();
    assert!(faders.is_empty());
    assert_eq!((groups[0].pads[0].fader_id.clone(), groups[0].pads[0].volume), (None, 0.6));
    r.ms(300);
    assert!(r.reopen().1.is_empty(), "a pending fader save does not bring it back");
}

#[test]
fn assign_to_fader_takes_fader_volume() {
    let mut r = rig();
    let id = r.ctl.add_fader("Music".into()).unwrap();
    r.ctl.update_fader_volume(0, 0.3).unwrap();
    r.ctl.assign_pad_fader(4, Some(id.clone())).unwrap();
    assert_eq!(r.pad(4).volume, 0.3);
    let saved = r.saved_pad(0, 4);
    assert_eq!((saved.fader_id, saved.volume), (Some(id), 0.3));
    r.ctl.assign_pad_fader(4, None).unwrap();
    let saved = r.saved_pad(0, 4);
    assert_eq!((saved.fader_id, saved.volume), (None, 0.3));
}

// ---- banks ----

#[test]
fn add_and_rename_bank() {
    let mut r = rig();
    assert_eq!((r.snap().banks[0].id.as_str(), r.snap().banks[0].name.as_str()), ("default", "Default"));
    r.ctl.add_bank("ടാബ് Two".into()).unwrap();
    let s = r.snap();
    assert_eq!(s.active_bank, 1, "a new bank is shown");
    assert_eq!(s.banks[1].name, "ടാബ് Two");
    assert!(s.banks[1].id.parse::<u128>().is_ok());
    let names: Vec<_> = s.banks[1].pads.iter().map(|p| p.name.clone()).collect();
    assert_eq!(names, (1..=20).map(|n| format!("Pad {n}")).collect::<Vec<_>>());
    r.ctl.rename_bank(0, "Main".into()).unwrap();
    let saved = r.reopen().0;
    assert_eq!(saved.len(), 2);
    assert_eq!((saved[0].name.as_str(), saved[1].pads.len()), ("Main", 20));
}

#[test]
fn last_bank_cannot_be_deleted() {
    let mut r = rig();
    assert_eq!(r.ctl.delete_bank(0), Err(CtlError::LastBank));
    assert_eq!(r.reopen().0.len(), 1);
}

#[test]
fn delete_bank_removes_its_library_copies() {
    let mut r = rig();
    r.assign(0, "a.wav");
    r.ctl.add_bank("Two".into()).unwrap();
    r.assign(0, "b.wav");
    let shared = r.lib("a.wav");
    r.ctl.assign_file(1, &shared).unwrap();
    r.ctl.add_bank("Three".into()).unwrap();
    r.ctl.switch_tab(1).unwrap();
    r.ctl.delete_bank(1).unwrap();
    assert!(!r.lib("b.wav").exists());
    assert!(shared.is_file(), "bank 0 still uses it");
    let s = r.snap();
    assert_eq!(s.banks.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Default", "Three"]);
    assert_eq!(s.active_bank, 1, "the next bank is shown");
    let saved = r.reopen().0;
    assert_eq!(saved.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Default", "Three"]);
    // Deleting a bank before the shown one keeps showing it.
    r.ctl.delete_bank(0).unwrap();
    assert_eq!((r.snap().active_bank, r.snap().banks[0].name.as_str()), (0, "Three"));
}

// ---- devices ----

#[test]
fn global_device_change_debounced_400ms_and_carries_volume_loop_routing_background() {
    let mut r = rig();
    r.assign(0, "a.wav");
    r.ctl.update_pad_volume(0, 0.5).unwrap();
    r.ctl.set_pad_looping(0, true).unwrap();
    r.ctl.set_pad_background(0, true).unwrap();
    r.ctl.set_pad_output(0, None, Some(vec![1])).unwrap(); // same device: applies at once
    assert_eq!(r.pad(0).output_channels, Some(vec![1]));
    r.play_until_playing(0);
    let (l, rt) = last_frame(&r, DEV, RATE as usize / 2);
    assert_eq!(l, 0.0);
    close(rt as f64, (SAMPLE * 0.125) as f64, 1e-3);
    let old = r.engine.snapshot().voices[0].voice;

    r.ctl.select_global_device(Some(DEV.into()));
    r.ms(200);
    r.ctl.select_global_device(Some(DEV2.into())); // restarts the debounce
    r.ms(399);
    assert_eq!(r.snap().settings.selected_audio_device_name, None);
    assert_eq!(r.engine.snapshot().voices[0].voice, old);
    r.ms(1);
    assert_eq!(r.snap().settings.selected_audio_device_name.as_deref(), Some(DEV2));
    r.until("restarted", |r| {
        r.state(0) == PadState::Playing && r.engine.snapshot().voices.iter().all(|v| v.voice != old)
    });
    let v = r.engine.snapshot().voices;
    assert_eq!(v.len(), 1);
    assert!(v[0].looping);
    close(v[0].position_s, 0.5, 0.02);
    let (l, rt) = last_frame(&r, DEV2, 4800);
    assert_eq!(l, 0.0, "routing kept");
    close(rt as f64, (SAMPLE * 0.125) as f64, 1e-3);
    assert!(last_frame(&r, DEV, 256) == (0.0, 0.0), "nothing left on the old device");
    let t = r.ctl.transport_snapshot();
    assert_eq!((t.active_voices, t.remaining_seconds), (1, 0.0), "still background");
    let s = r.reopen().2;
    assert_eq!((s.selected_audio_device_name.as_deref(), s.selected_audio_device_id), (Some(DEV2), Some(1)));
}

#[test]
fn per_pad_device_change_debounced_300ms_resets_channels() {
    let mut r = rig();
    r.assign(0, "a.wav");
    r.ctl.set_pad_output(0, None, Some(vec![1])).unwrap();
    r.play_until_playing(0);
    r.ctl.set_pad_output(0, Some(DEV2.into()), Some(vec![0])).unwrap();
    r.ms(299);
    let p = r.pad(0);
    assert_eq!((p.device_name, p.output_channels), (None, Some(vec![1])));
    r.ms(1);
    let p = r.pad(0);
    assert_eq!((p.device_name.as_deref(), p.output_channels), (Some(DEV2), None));
    let saved = r.saved_pad(0, 0);
    assert_eq!((saved.device_name.as_deref(), saved.output_channels), (Some(DEV2), None));
    assert_eq!(r.state(0), PadState::Starting, "restarted at once");
    r.until("restarted on the pad's device", |r| r.state(0) == PadState::Playing);
    let (l, rt) = last_frame(&r, DEV2, 4800);
    close(l as f64, SAMPLE as f64, 1e-3);
    close(rt as f64, SAMPLE as f64, 1e-3);
}

#[test]
fn upgraded_pads_with_reset_devices_emit_one_notice() {
    let dir = tempfile::tempdir().unwrap();
    make_v1_fixture::make_v1(dir.path());
    let (storage, report) = Storage::open(dir.path()).unwrap();
    assert!(report.reset_pad_devices > 0);
    let sink = Arc::new(NullSinkFactory::default());
    let engine = Engine::start(sink as Arc<dyn SinkFactory>, EngineSettings::default()).unwrap();
    let em = Arc::new(RecordingEmitter::default());
    let clock = Arc::new(ManualClock::default());
    let mut ctl =
        Controller::new(storage, engine.clone(), engine.events(), em.clone() as Arc<dyn Emitter>, clock as Arc<dyn Clock>).unwrap();
    ctl.set_upgrade_report(report.reset_pad_devices);
    ctl.set_upgrade_report(report.reset_pad_devices);
    ctl.tick();
    assert_eq!(*em.notices.lock().unwrap(), vec![UPGRADE_NOTICE.to_string()]);

    let mut r = rig();
    r.ctl.set_upgrade_report(0);
    r.ctl.tick();
    assert!(r.notices().is_empty());
}

#[test]
fn pending_pad_device_follows_its_pad_when_pads_or_banks_go() {
    let mut r = rig();
    r.ctl.add_bank("Two".into()).unwrap();
    r.ctl.set_pad_output(3, Some(DEV2.into()), None).unwrap();
    r.ctl.set_pad_output(1, Some(DEV2.into()), None).unwrap();
    r.ctl.remove_pad(1).unwrap(); // its own pending change goes with it
    r.ms(300);
    let names: Vec<_> = r.snap().banks[1].pads.iter().map(|p| (p.name.clone(), p.device_name.clone())).collect();
    assert_eq!(names[2], ("Pad 4".to_string(), Some(DEV2.to_string())));
    assert!(names.iter().filter(|(_, d)| d.is_some()).count() == 1, "{names:?}");

    r.ctl.set_pad_output(5, Some(DEV2.into()), None).unwrap();
    r.ctl.delete_bank(0).unwrap(); // bank 1 becomes bank 0 and stays shown
    r.ms(300);
    assert_eq!(r.pad(5).device_name.as_deref(), Some(DEV2));
    assert_eq!(r.saved_pad(0, 5).device_name.as_deref(), Some(DEV2));
}

#[test]
fn bank_order_survives_deletes_then_renames() {
    let mut r = rig();
    for name in ["B", "C", "D", "E"] {
        r.ctl.add_bank(name.into()).unwrap();
    }
    r.ctl.delete_bank(0).unwrap();
    r.ctl.delete_bank(0).unwrap();
    r.ctl.rename_bank(2, "E2".into()).unwrap();
    let names: Vec<_> = r.reopen().0.iter().map(|g| g.name.clone()).collect();
    assert_eq!(names, ["C", "D", "E2"]);
}

// ---- fix round 1 ----

#[test]
fn clear_keeps_a_background_pad_in_the_background() {
    let mut r = rig();
    for i in [0, 1] {
        r.assign(i, "a.wav");
        r.ctl.set_pad_shortcut(i, Some(["A", "B"][i].into())).unwrap();
    }
    r.ctl.set_pad_background(0, true).unwrap();
    r.ctl.clear_pad(0).unwrap();
    r.ctl.clear_pad(1).unwrap();
    for (i, bg) in [(0, true), (1, false)] {
        let p = r.pad(i);
        assert_eq!((p.is_background, p.keyboard_shortcut, p.path), (bg, None, None));
        let s = r.saved_pad(0, i);
        assert_eq!((s.is_background, s.keyboard_shortcut, s.path), (bg, None, None));
    }
}

#[test]
fn flush_pending_applies_pending_device_choices() {
    let mut r = rig();
    r.ctl.select_global_device(Some(DEV2.into()));
    r.ctl.set_pad_output(3, Some(DEV2.into()), None).unwrap();
    r.ctl.flush_pending();
    let (groups, _, settings) = r.reopen();
    assert_eq!(settings.selected_audio_device_name.as_deref(), Some(DEV2));
    assert_eq!(groups[0].pads[3].device_name.as_deref(), Some(DEV2));
}

#[test]
fn reselecting_the_current_global_device_is_a_noop() {
    let mut r = rig();
    r.ctl.select_global_device(Some(DEV2.into()));
    r.ms(400);
    r.assign(0, "a.wav");
    r.play_until_playing(0);
    let voice = r.engine.snapshot().voices[0].voice;
    r.ctl.select_global_device(Some(DEV2.into()));
    r.ms(400);
    assert_eq!(r.state(0), PadState::Playing);
    assert_eq!(r.engine.snapshot().voices[0].voice, voice, "no restart");
    // Going back to the current device cancels a pending change.
    r.ctl.select_global_device(Some(DEV.into()));
    r.ms(100);
    r.ctl.select_global_device(Some(DEV2.into()));
    r.ms(400);
    assert_eq!(r.snap().settings.selected_audio_device_name.as_deref(), Some(DEV2));
    assert_eq!(r.engine.snapshot().voices[0].voice, voice, "no restart");
}

#[test]
fn names_are_trimmed_capped_and_never_empty() {
    let mut r = rig();
    let id = r.ctl.add_fader("  Music ".into()).unwrap();
    r.ctl.rename_pad(0, "  Intro  ".into()).unwrap();
    r.ctl.add_bank(" Two ".into()).unwrap();
    assert_eq!(r.pad(0).name, "Pad 1", "bank Two is shown");
    r.ctl.switch_tab(0).unwrap();
    assert_eq!(r.pad(0).name, "Intro");
    assert_eq!(r.snap().faders[0].name, "Music");
    assert_eq!(r.snap().banks[1].name, "Two");
    let empty = CtlError::EmptyName;
    assert_eq!(empty.to_string(), "Name cannot be empty");
    assert_eq!(r.ctl.rename_pad(0, " \t ".into()), Err(empty.clone()));
    assert_eq!(r.ctl.rename_fader(&id, "".into()), Err(empty.clone()));
    assert_eq!(r.ctl.rename_bank(0, "  ".into()), Err(empty.clone()));
    assert_eq!(r.ctl.add_bank(" ".into()), Err(empty.clone()));
    assert_eq!(r.ctl.add_fader("".into()), Err(empty));
    assert_eq!((r.snap().banks.len(), r.snap().faders.len()), (2, 1));
    assert_eq!(r.pad(0).name, "Intro");
    // Capped at 120 characters on a char boundary.
    r.ctl.rename_pad(0, "ആ".repeat(200)).unwrap();
    assert_eq!(r.pad(0).name, "ആ".repeat(120));
    r.ctl.rename_bank(0, "x".repeat(121)).unwrap();
    assert_eq!(r.reopen().0[0].name, "x".repeat(120));
}

#[test]
fn remove_pad_keeps_a_library_copy_another_pad_uses() {
    let mut r = rig();
    r.assign(0, "a.wav");
    let a = r.lib("a.wav");
    r.ctl.assign_file(1, &a).unwrap();
    r.ctl.remove_pad(0).unwrap();
    assert!(a.is_file());
    assert_eq!(r.path(0), Some(s(&a)));
    r.play_until_playing(0);
}

#[test]
fn assign_pad_fader_with_unknown_id_leaves_the_pad_unchanged() {
    let mut r = rig();
    let id = r.ctl.add_fader("Music".into()).unwrap();
    r.ctl.update_fader_volume(0, 0.4).unwrap();
    r.ctl.update_pad_volume(2, 0.7).unwrap();
    r.ctl.assign_pad_fader(2, Some(id.clone())).unwrap();
    r.ctl.update_pad_volume(2, 0.6).unwrap();
    assert_eq!(r.ctl.assign_pad_fader(2, Some("nope".into())), Err(CtlError::InvalidIndex));
    let p = r.pad(2);
    assert_eq!((p.fader_id, p.volume), (Some(id), 0.6));
}

#[test]
fn an_outside_path_used_in_two_banks_is_copied_in_once() {
    let mut r = rig_with(|dir, st| {
        for (k, id) in ["default", "g2"].iter().enumerate() {
            let mut pads: Vec<Pad> = (1..=20).map(Pad::empty).collect();
            pads[0].path = Some(s(&dir.join("src").join("a.wav")));
            st.save_group(&PadGroup { id: id.to_string(), name: id.to_string(), pads }, k).unwrap();
        }
    });
    let copy = s(&r.lib("a.wav"));
    assert_eq!(r.path(0), Some(copy.clone()));
    r.ctl.switch_tab(1).unwrap();
    assert_eq!(r.path(0), Some(copy));
    assert_eq!(std::fs::read_dir(r.dir.path().join("lib")).unwrap().count(), 1);
}

#[test]
fn a_pad_takes_its_file_name_until_it_is_renamed() {
    let mut r = rig();
    r.assign(0, "a.wav");
    assert_eq!(r.pad(0).name, "a");
    r.ctl.rename_pad(0, "Intro".into()).unwrap();
    r.assign(0, "b.wav");
    assert_eq!(r.pad(0).name, "Intro");
}

#[test]
fn a_pad_change_at_idle_resends_transport_so_the_ui_does_not_keep_the_old_state() {
    let mut r = rig();
    r.assign(0, "a.wav");
    r.ms(40);
    let t = r.em.transports.lock().unwrap().last().cloned().expect("transport sent with the state");
    assert_eq!(t.pads[0].state, PadState::Stopped);
    r.ctl.clear_pad(0).unwrap();
    r.ms(40);
    let t = r.em.transports.lock().unwrap().last().cloned().unwrap();
    assert_eq!(t.pads[0].state, PadState::Empty);
}
