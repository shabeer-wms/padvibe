//! Pad features on the controller: play modes, fades, panic, choke groups, the stopAll kind,
//! follow-next, trim, the pad setters, move/swap/copy and bank navigation. Null device, manual
//! clock; every wait is bounded.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use padvibe_lib::audio::engine::{Engine, EngineHandle, EngineSettings};
use padvibe_lib::audio::sink::{NullSinkFactory, SinkFactory};
use padvibe_lib::clock::{Clock, ManualClock};
use padvibe_lib::controller::{Controller, CtlError};
use padvibe_lib::model::{Pad, PadGroup, PadKind, PadMoveMode, PlayMode, DEFAULT_PAD_COLOR};
use padvibe_lib::snapshot::{Emitter, PadState, RecordingEmitter};
use padvibe_lib::storage::Storage;

const DEV: &str = "Null Output";
const RATE: u32 = 48000;
const TIMEOUT: Duration = Duration::from_secs(3);

/// Frames of `s` seconds at the device rate.
fn fr(s: f64) -> usize {
    (s * RATE as f64) as usize
}

/// Bank 0 (8 pads): 0 a.wav, 1 b.wav, 2 empty, 3 c.wav, 4 a.wav (shares 0's file), 5 d.wav,
/// 6 and 7 empty. Bank 1 ("Two"), bank 2 ("Three"): 1 pad each, empty. Every file is 1 s.
struct Rig {
    sink: Arc<NullSinkFactory>,
    engine: EngineHandle,
    ctl: Controller,
    clock: Arc<ManualClock>,
    dir: tempfile::TempDir,
}

fn write_wav(path: &Path) {
    let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..RATE {
        w.write_sample(0.25f32).unwrap();
    }
    w.finalize().unwrap();
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let p = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    for name in ["a.wav", "b.wav", "c.wav", "d.wav", "e.wav"] {
        write_wav(&dir.path().join(name));
    }
    {
        let (storage, _) = Storage::open(&dir.path().join("db")).unwrap();
        let mut pads: Vec<Pad> = (1..=8).map(Pad::empty).collect();
        pads[0].path = Some(p("a.wav"));
        pads[1].path = Some(p("b.wav"));
        pads[3].path = Some(p("c.wav"));
        pads[4].path = Some(p("a.wav"));
        pads[5].path = Some(p("d.wav"));
        storage.save_group(&PadGroup { id: "default".into(), name: "Default".into(), pads }, 0).unwrap();
        storage.save_group(&PadGroup { id: "g2".into(), name: "Two".into(), pads: vec![Pad::empty(1)] }, 1).unwrap();
        storage.save_group(&PadGroup { id: "g3".into(), name: "Three".into(), pads: vec![Pad::empty(1)] }, 2).unwrap();
    }
    let (storage, _) = Storage::open(&dir.path().join("db")).unwrap();
    let sink = Arc::new(NullSinkFactory::default());
    let engine = Engine::start(sink.clone() as Arc<dyn SinkFactory>, EngineSettings::default()).unwrap();
    let em = Arc::new(RecordingEmitter::default());
    let clock = Arc::new(ManualClock::default());
    let ctl = Controller::new(storage, engine.clone(), engine.events(), em as Arc<dyn Emitter>, clock.clone() as Arc<dyn Clock>)
        .unwrap();
    Rig { sink, engine, ctl, clock, dir }
}

impl Rig {
    fn until(&mut self, what: &str, cond: impl Fn(&Rig) -> bool) {
        let end = Instant::now() + TIMEOUT;
        loop {
            self.sink.pump(DEV, 0);
            self.ctl.tick();
            if cond(self) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Lets the engine take its queued commands (pumping 0 frames) for a few ms.
    fn settle(&mut self) {
        for _ in 0..20 {
            self.sink.pump(DEV, 0);
            self.ctl.tick();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Plays `frames` of audio, in blocks, then refreshes.
    fn advance(&mut self, frames: usize) {
        let mut left = frames;
        while left > 0 {
            let n = left.min(480);
            self.sink.pump(DEV, n);
            left -= n;
        }
        self.ctl.tick();
    }

    fn state(&self, i: usize) -> PadState {
        self.ctl.pad_state(i).unwrap()
    }

    fn voices(&self) -> usize {
        self.engine.snapshot().voices.len()
    }

    fn play(&mut self, i: usize) {
        self.ctl.play_pad(i).unwrap();
        self.until("playing", |r| r.state(i) == PadState::Playing);
    }

    fn view(&self, i: usize) -> padvibe_lib::snapshot::PadView {
        let s = self.ctl.state_snapshot();
        s.banks[s.active_bank].pads[i].clone()
    }

    fn reopen(&self, bank: usize) -> Vec<Pad> {
        let (s, _) = Storage::open(&self.dir.path().join("db")).unwrap();
        s.load_groups().unwrap()[bank].pads.clone()
    }

    fn file(&self, name: &str) -> String {
        self.dir.path().join(name).to_string_lossy().into_owned()
    }
}

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} is not within {tol} of {b}");
}

// ---- play modes ----

#[test]
fn toggle_pause_fades_out_and_stores_the_fade_start() {
    let mut r = rig();
    r.ctl.set_pad_fades(0, 0, 300).unwrap();
    r.play(0);
    r.advance(fr(0.5));
    r.ctl.play_pad(0).unwrap();
    assert_eq!(r.state(0), PadState::Paused);
    r.settle();
    r.advance(fr(0.1));
    assert_eq!(r.voices(), 1, "still fading");
    r.advance(fr(0.3));
    r.until("faded", |r| r.voices() == 0);
    assert_eq!(r.state(0), PadState::Paused);
    close(r.view(0).position_seconds, 0.5, 0.05);
    r.play(0);
    close(r.view(0).position_seconds, 0.5, 0.05);
}

#[test]
fn restart_mode_restarts_from_the_start_and_stops_the_old_voice() {
    let mut r = rig();
    r.ctl.set_pad_play_mode(0, PlayMode::Restart).unwrap();
    r.play(0);
    r.advance(fr(0.5));
    r.ctl.play_pad(0).unwrap();
    assert_eq!(r.state(0), PadState::Starting);
    r.until("restarted", |r| r.state(0) == PadState::Playing && r.voices() == 1);
    close(r.view(0).position_seconds, 0.0, 0.02);
}

#[test]
fn restart_mode_with_fade_out_overlaps_only_for_the_fade() {
    let mut r = rig();
    r.ctl.set_pad_play_mode(0, PlayMode::Restart).unwrap();
    r.ctl.set_pad_fades(0, 0, 200).unwrap();
    r.play(0);
    r.advance(fr(0.3));
    r.ctl.play_pad(0).unwrap();
    r.until("restarted", |r| r.state(0) == PadState::Playing);
    r.advance(fr(0.05));
    assert_eq!(r.voices(), 2, "the old voice fades under the new one");
    r.advance(fr(0.2));
    r.until("old voice gone", |r| r.voices() == 1);
    assert_eq!(r.state(0), PadState::Playing);
}

#[test]
fn stop_mode_fades_out_and_clears_the_position() {
    let mut r = rig();
    r.ctl.set_pad_play_mode(0, PlayMode::Stop).unwrap();
    r.ctl.set_pad_fades(0, 0, 200).unwrap();
    r.play(0);
    r.advance(fr(0.4));
    r.ctl.play_pad(0).unwrap();
    assert_eq!(r.state(0), PadState::Stopped);
    r.settle();
    r.advance(fr(0.05));
    assert_eq!(r.voices(), 1, "fading");
    r.advance(fr(0.2));
    r.until("faded", |r| r.voices() == 0);
    assert_eq!(r.state(0), PadState::Stopped);
    assert_eq!(r.view(0).position_seconds, 0.0);
    r.play(0);
    close(r.view(0).position_seconds, 0.0, 0.02);
}

#[test]
fn stop_mode_without_fade_stops_at_once() {
    let mut r = rig();
    r.ctl.set_pad_play_mode(0, PlayMode::Stop).unwrap();
    r.play(0);
    r.ctl.play_pad(0).unwrap();
    r.settle();
    r.advance(480);
    assert_eq!(r.voices(), 0);
}

#[test]
fn ignore_mode_does_nothing_while_playing_or_starting() {
    let mut r = rig();
    r.ctl.set_pad_play_mode(0, PlayMode::Ignore).unwrap();
    r.ctl.play_pad(0).unwrap();
    r.ctl.play_pad(0).unwrap();
    assert_eq!(r.state(0), PadState::Starting);
    r.until("playing", |r| r.state(0) == PadState::Playing);
    r.advance(fr(0.3));
    r.ctl.play_pad(0).unwrap();
    r.settle();
    assert_eq!(r.state(0), PadState::Playing);
    assert_eq!(r.voices(), 1);
    close(r.view(0).position_seconds, 0.3, 0.05);
}

#[test]
fn hold_mode_plays_while_held_and_release_stops_with_fade() {
    let mut r = rig();
    r.ctl.set_pad_play_mode(0, PlayMode::Hold).unwrap();
    r.ctl.set_pad_fades(0, 0, 200).unwrap();
    r.ctl.release_pad(0).unwrap(); // not playing: no-op
    assert_eq!(r.state(0), PadState::Stopped);
    r.play(0);
    r.ctl.play_pad(0).unwrap(); // a repeat while held is ignored
    assert_eq!(r.state(0), PadState::Playing);
    r.advance(fr(0.3));
    r.ctl.release_pad(0).unwrap();
    assert_eq!(r.state(0), PadState::Stopped);
    r.settle();
    r.advance(fr(0.05));
    assert_eq!(r.voices(), 1, "fading out");
    r.advance(fr(0.2));
    r.until("faded", |r| r.voices() == 0);
    // the next press starts from the start again
    r.play(0);
    close(r.view(0).position_seconds, 0.0, 0.02);
}

#[test]
fn hold_release_while_starting_stops_it() {
    let mut r = rig();
    r.ctl.set_pad_play_mode(0, PlayMode::Hold).unwrap();
    r.ctl.play_pad(0).unwrap();
    r.ctl.release_pad(0).unwrap();
    assert_eq!(r.state(0), PadState::Stopped);
    r.settle();
    r.advance(480);
    r.until("no voice", |r| r.voices() == 0);
    assert_eq!(r.state(0), PadState::Stopped);
}

#[test]
fn release_of_a_non_hold_pad_does_nothing() {
    let mut r = rig();
    r.play(0);
    r.ctl.release_pad(0).unwrap();
    assert_eq!(r.state(0), PadState::Playing);
    assert_eq!(r.ctl.release_pad(99), Err(CtlError::InvalidIndex));
}

#[test]
fn forced_restart_restarts_a_playing_pad_in_any_mode() {
    for mode in [PlayMode::Toggle, PlayMode::Ignore, PlayMode::Stop, PlayMode::Hold] {
        let mut r = rig();
        r.ctl.set_pad_play_mode(0, mode).unwrap();
        r.play(0);
        r.advance(fr(0.4));
        r.ctl.restart_pad_forced(0).unwrap();
        r.until("restarted", |r| r.state(0) == PadState::Playing && r.voices() == 1);
        close(r.view(0).position_seconds, 0.0, 0.02);
    }
}

#[test]
fn forced_restart_of_a_paused_pad_starts_from_the_start() {
    let mut r = rig();
    r.play(0);
    r.advance(fr(0.4));
    r.ctl.play_pad(0).unwrap();
    r.until("paused", |r| r.voices() == 0);
    r.ctl.restart_pad_forced(0).unwrap();
    r.until("playing", |r| r.state(0) == PadState::Playing);
    close(r.view(0).position_seconds, 0.0, 0.02);
}

// ---- fades and trim reach the engine ----

#[test]
fn trim_sets_the_region_and_display_is_region_relative() {
    let mut r = rig();
    r.ctl.set_pad_trim(0, 0.25, Some(0.75)).unwrap();
    r.play(0);
    let v = r.view(0);
    close(v.position_seconds, 0.0, 0.02);
    close(v.duration_seconds, 0.5, 0.001);
    let t = r.ctl.transport_snapshot();
    close(t.pads[0].duration_seconds, 0.5, 0.001);
    close(t.remaining_seconds, 0.5, 0.02);
    r.advance(fr(0.2));
    close(r.view(0).position_seconds, 0.2, 0.02);
    r.advance(fr(0.35));
    r.until("ended at the trim end", |r| r.state(0) == PadState::Stopped);
}

#[test]
fn a_resume_inside_the_region_and_a_stale_cursor_before_it_clamp() {
    let mut r = rig();
    r.ctl.seek_pad(0, 0.0).unwrap();
    r.ctl.set_pad_trim(0, 0.5, None).unwrap();
    r.play(0);
    // the engine position is absolute: 0.5 s into the file is 0 on the pad
    close(r.engine.snapshot().voices[0].position_s, 0.5, 0.02);
    close(r.view(0).position_seconds, 0.0, 0.02);
}

#[test]
fn fade_in_ramps_from_silence() {
    let mut r = rig();
    r.ctl.set_pad_fades(0, 500, 0).unwrap();
    r.play(0);
    let first = r.sink.pump(DEV, 480);
    let peak = first.iter().fold(0f32, |m, s| m.max(s.abs()));
    assert!(peak < 0.25 * 0.5, "the first 10 ms of a 500 ms fade-in is quiet: {peak}");
}

// ---- panic ----

#[test]
fn panic_first_fades_all_and_a_second_press_within_2s_stops_at_once() {
    let mut r = rig();
    r.play(0);
    r.play(1);
    r.ctl.panic_stop();
    assert_eq!(r.state(0), PadState::Stopped);
    assert_eq!(r.state(1), PadState::Stopped);
    r.settle();
    r.advance(fr(0.1));
    assert_eq!(r.voices(), 2, "fading over 800 ms");
    r.clock.advance(Duration::from_millis(1500));
    r.ctl.panic_stop();
    r.settle();
    r.advance(480);
    r.until("hard stop", |r| r.voices() == 0);
}

#[test]
fn panic_after_2s_is_a_first_press_again() {
    let mut r = rig();
    r.play(0);
    r.ctl.panic_stop();
    r.settle();
    r.advance(fr(0.85));
    r.until("faded", |r| r.voices() == 0);
    r.clock.advance(Duration::from_millis(2100));
    r.play(1);
    r.ctl.panic_stop();
    r.settle();
    r.advance(fr(0.1));
    assert_eq!(r.voices(), 1, "a fade again, not a hard stop");
}

// ---- choke groups ----

#[test]
fn choke_fades_peers_in_the_group_only() {
    let mut r = rig();
    for i in [0, 1, 3, 4] {
        r.ctl.set_pad_choke(i, Some(1)).unwrap();
    }
    r.ctl.set_pad_choke(5, Some(2)).unwrap();
    r.ctl.set_pad_fades(1, 0, 300).unwrap();
    r.play(1);
    r.play(5);
    r.play(3);
    // 3 choked 1 (with 1's 300 ms fade-out); 5 is in another group
    assert_eq!(r.state(1), PadState::Stopped);
    assert_eq!(r.state(5), PadState::Playing);
    r.advance(fr(0.1));
    assert_eq!(r.voices(), 3, "pad 1 fades for 300 ms");
    r.advance(fr(0.25));
    r.until("pad 1 faded", |r| r.voices() == 2);
    // pad 0 chokes 3 (minimum 60 ms fade) but not 4, which shares its file
    r.play(0);
    assert_eq!(r.state(3), PadState::Stopped);
    assert_eq!(r.state(4), PadState::Playing);
    assert_eq!(r.state(0), PadState::Playing);
    r.advance(fr(0.1));
    r.until("pad 3 faded", |r| r.voices() == 2);
}

#[test]
fn choke_out_of_range_is_rejected_and_persists() {
    let mut r = rig();
    assert_eq!(r.ctl.set_pad_choke(0, Some(0)), Err(CtlError::InvalidValue));
    assert_eq!(r.ctl.set_pad_choke(0, Some(9)), Err(CtlError::InvalidValue));
    r.ctl.set_pad_choke(0, Some(8)).unwrap();
    assert_eq!(r.reopen(0)[0].choke_group, Some(8));
    r.ctl.set_pad_choke(0, None).unwrap();
    assert_eq!(r.reopen(0)[0].choke_group, None);
}

// ---- stopAll pads ----

#[test]
fn stop_all_pad_fades_everything_and_never_plays() {
    let mut r = rig();
    r.ctl.set_pad_kind(2, PadKind::StopAll).unwrap();
    r.play(0);
    r.play(1);
    r.ctl.play_pad(2).unwrap();
    assert_eq!(r.state(0), PadState::Stopped);
    assert_eq!(r.state(1), PadState::Stopped);
    assert_eq!(r.state(2), PadState::Empty);
    r.settle();
    r.advance(fr(0.1));
    assert_eq!(r.voices(), 2, "an 800 ms fade");
    r.advance(fr(0.8));
    r.until("faded", |r| r.voices() == 0);
}

#[test]
fn stop_all_pad_refuses_a_file_and_switching_kind_clears_the_file() {
    let mut r = rig();
    r.ctl.set_pad_kind(2, PadKind::StopAll).unwrap();
    let e = r.ctl.assign_file(2, Path::new(&r.file("e.wav"))).unwrap_err();
    assert_eq!(e, CtlError::StopAllPad);
    assert!(!e.to_string().is_empty());
    r.ctl.set_pad_kind(3, PadKind::StopAll).unwrap();
    assert_eq!(r.view(3).path, None);
    assert_eq!(r.reopen(0)[3].kind, PadKind::StopAll);
    r.ctl.set_pad_kind(3, PadKind::Sample).unwrap();
    r.ctl.assign_file(3, Path::new(&r.file("e.wav"))).unwrap();
    assert_eq!(r.reopen(0)[3].kind, PadKind::Sample);
}

// ---- follow-next ----

fn trim_short(r: &mut Rig, pads: &[usize]) {
    for &i in pads {
        r.ctl.set_pad_trim(i, 0.0, Some(0.2)).unwrap();
    }
}

#[test]
fn follow_chain_skips_empty_and_stop_all_pads_and_stops_at_a_pad_without_follow() {
    let mut r = rig();
    trim_short(&mut r, &[0, 1, 3, 5]);
    r.ctl.set_pad_follow(0, true).unwrap();
    r.ctl.set_pad_follow(1, true).unwrap();
    r.ctl.set_pad_kind(2, PadKind::StopAll).unwrap();
    // 0 -> 1 -> (2 stopAll skipped) -> 3, which has no follow: 4 and 5 never start
    r.play(0);
    r.advance(fr(0.25));
    r.until("pad 1 follows", |r| r.state(1) == PadState::Playing);
    r.advance(fr(0.25));
    r.until("pad 3 follows", |r| r.state(3) == PadState::Playing);
    r.advance(fr(0.25));
    r.until("pad 3 ended", |r| r.state(3) == PadState::Stopped);
    r.settle();
    assert_eq!(r.state(4), PadState::Stopped);
    assert_eq!(r.state(5), PadState::Stopped);
    assert_eq!(r.voices(), 0);
}

#[test]
fn follow_stops_at_the_last_pad_without_wrapping() {
    let mut r = rig();
    trim_short(&mut r, &[0, 5]);
    r.ctl.set_pad_follow(5, true).unwrap();
    r.play(5);
    r.advance(fr(0.25));
    r.until("ended", |r| r.state(5) == PadState::Stopped);
    r.settle();
    assert_eq!(r.state(0), PadState::Stopped);
    assert_eq!(r.voices(), 0);
}

#[test]
fn no_follow_on_stop_choke_or_panic() {
    let mut r = rig();
    r.ctl.set_pad_follow(0, true).unwrap();
    // stop
    r.play(0);
    r.ctl.stop_pad(0).unwrap();
    r.settle();
    r.advance(480);
    r.settle();
    assert_eq!(r.state(1), PadState::Stopped);
    // choke
    r.ctl.set_pad_choke(0, Some(3)).unwrap();
    r.ctl.set_pad_choke(5, Some(3)).unwrap();
    r.play(0);
    r.play(5);
    r.advance(fr(0.1));
    r.until("choked", |r| r.voices() == 1);
    r.settle();
    assert_eq!(r.state(1), PadState::Stopped);
    // panic
    r.ctl.stop_all();
    r.play(0);
    r.ctl.panic_stop();
    r.settle();
    r.advance(fr(0.85));
    r.until("faded", |r| r.voices() == 0);
    r.settle();
    assert_eq!(r.state(1), PadState::Stopped);
}

#[test]
fn follow_counts_a_natural_end_with_an_automatic_fade_out() {
    let mut r = rig();
    trim_short(&mut r, &[0]);
    r.ctl.set_pad_fades(0, 0, 100).unwrap();
    r.ctl.set_pad_follow(0, true).unwrap();
    r.play(0);
    r.advance(fr(0.25));
    r.until("pad 1 follows", |r| r.state(1) == PadState::Playing);
}

// ---- setters ----

#[test]
fn setters_validate_and_persist() {
    let mut r = rig();
    r.ctl.set_pad_play_mode(0, PlayMode::Hold).unwrap();
    r.ctl.set_pad_fades(0, 20_000, 250).unwrap();
    r.ctl.set_pad_follow(0, true).unwrap();
    r.ctl.set_pad_color(0, Some(0xFF112233)).unwrap();
    r.ctl.set_pad_trim(0, 0.1, Some(0.9)).unwrap();
    let p = &r.reopen(0)[0];
    assert_eq!(p.play_mode, PlayMode::Hold);
    assert_eq!((p.fade_in_ms, p.fade_out_ms), (10_000, 250), "fades clamp to 10 s");
    assert!(p.follow_next);
    assert_eq!(p.color, Some(0xFF112233));
    assert_eq!((p.trim_start, p.trim_end), (0.1, Some(0.9)));
    let v = r.view(0);
    assert_eq!((v.play_mode, v.fade_in_ms, v.follow_next, v.color), (PlayMode::Hold, 10_000, true, Some(0xFF112233)));
    r.ctl.set_pad_color(0, None).unwrap();
    assert_eq!(r.reopen(0)[0].color, Some(DEFAULT_PAD_COLOR));
    assert_eq!(r.view(0).color, Some(DEFAULT_PAD_COLOR));
    assert_eq!(r.ctl.set_pad_color(0, Some(-1)), Err(CtlError::InvalidValue));
    assert_eq!(r.ctl.set_pad_color(0, Some(0x1_0000_0000)), Err(CtlError::InvalidValue));
    assert_eq!(r.ctl.set_pad_play_mode(99, PlayMode::Stop), Err(CtlError::InvalidIndex));
    assert_eq!(r.ctl.set_pad_fades(99, 0, 0), Err(CtlError::InvalidIndex));
    assert_eq!(r.ctl.set_pad_follow(99, true), Err(CtlError::InvalidIndex));
}

#[test]
fn trim_validation() {
    let mut r = rig();
    assert_eq!(r.ctl.set_pad_trim(0, -0.1, None), Err(CtlError::InvalidTrim));
    assert_eq!(r.ctl.set_pad_trim(0, f64::NAN, None), Err(CtlError::InvalidTrim));
    assert_eq!(r.ctl.set_pad_trim(0, 0.5, Some(0.52)), Err(CtlError::InvalidTrim), "end within 50 ms of start");
    assert_eq!(r.ctl.set_pad_trim(0, 0.5, Some(f64::INFINITY)), Err(CtlError::InvalidTrim));
    // file length unknown until played: any end is accepted
    r.ctl.set_pad_trim(0, 0.0, Some(5.0)).unwrap();
    r.ctl.set_pad_trim(0, 0.0, None).unwrap();
    // once played the 1 s file length is known
    r.play(0);
    r.ctl.stop_pad(0).unwrap();
    assert_eq!(r.ctl.set_pad_trim(0, 0.0, Some(1.5)), Err(CtlError::InvalidTrim));
    assert_eq!(r.ctl.set_pad_trim(0, 0.99, None), Err(CtlError::InvalidTrim));
    r.ctl.set_pad_trim(0, 0.2, Some(1.0)).unwrap();
    assert_eq!(r.reopen(0)[0].trim_end, Some(1.0));
    assert_eq!(r.ctl.set_pad_trim(2, 0.0, None), Err(CtlError::InvalidTrim), "an empty pad has no file");
}

#[test]
fn detected_trim_is_applied_in_two_steps() {
    let mut r = rig();
    let (path, engine) = r.ctl.trim_analysis_target(0).unwrap();
    assert_eq!(path, r.file("a.wav"));
    let (first, last) = engine.analyze_silence(&path).unwrap();
    assert_eq!(r.ctl.apply_detected_trim(0, &path, first, last).unwrap(), (first, Some(last)));
    let p = &r.reopen(0)[0];
    assert_eq!((p.trim_start, p.trim_end), (first, Some(last)));
    // the pad changed meanwhile: refused
    assert!(r.ctl.apply_detected_trim(1, &path, first, last).is_err());
    assert!(r.ctl.trim_analysis_target(2).is_err(), "empty pad");
}

#[test]
fn pad_remaining_and_global_hotkeys_settings() {
    let mut r = rig();
    r.ctl.set_setting("padRemaining", "false").unwrap();
    r.ctl.set_setting("globalHotkeys", "true").unwrap();
    let s = r.ctl.state_snapshot().settings;
    assert!(!s.pad_remaining && s.global_hotkeys);
    assert_eq!(r.ctl.set_setting("padRemaining", "yes"), Err(CtlError::InvalidValue));
    assert_eq!(r.ctl.set_setting("globalHotkeys", ""), Err(CtlError::InvalidValue));
    let (st, _) = Storage::open(&r.dir.path().join("db")).unwrap();
    let s = st.load_settings().unwrap();
    assert!(!s.pad_remaining && s.global_hotkeys);
}

// ---- move / swap / copy ----

#[test]
fn move_into_an_empty_pad_takes_shortcut_and_midi_along() {
    let mut r = rig();
    r.ctl.set_pad_shortcut(0, Some("q".into())).unwrap();
    r.ctl.set_pad_midi(0, Some(5)).unwrap();
    r.ctl.move_pad(0, 6, PadMoveMode::Move).unwrap();
    for pads in [r.ctl.state_snapshot().banks[0].pads.iter().map(|p| (p.name.clone(), p.path.clone(), p.keyboard_shortcut.clone(), p.midi_note)).collect::<Vec<_>>(),
                 r.reopen(0).iter().map(|p| (p.name.clone(), p.path.clone(), p.keyboard_shortcut.clone(), p.midi_note)).collect()] {
        assert_eq!(pads[6], ("Pad 1".into(), Some(r.file("a.wav")), Some("Q".into()), Some(5)));
        assert_eq!(pads[0], ("Pad 1".into(), None, None, None), "an empty pad is left behind");
        assert_eq!(pads.len(), 8);
    }
}

#[test]
fn move_into_an_occupied_pad_swaps() {
    let mut r = rig();
    r.ctl.set_pad_shortcut(1, Some("W".into())).unwrap();
    r.ctl.move_pad(1, 3, PadMoveMode::Move).unwrap();
    let pads = r.reopen(0);
    assert_eq!(pads[3].path, Some(r.file("b.wav")));
    assert_eq!(pads[3].keyboard_shortcut.as_deref(), Some("W"));
    assert_eq!(pads[1].path, Some(r.file("c.wav")));
    assert_eq!(pads[1].keyboard_shortcut, None);
}

#[test]
fn swap_keeps_a_playing_pad_playing_at_its_new_index() {
    let mut r = rig();
    r.play(1);
    r.ctl.move_pad(1, 2, PadMoveMode::Swap).unwrap();
    assert_eq!(r.state(2), PadState::Playing);
    assert_eq!(r.state(1), PadState::Empty);
    assert_eq!(r.reopen(0)[2].name, "Pad 2");
}

#[test]
fn copy_duplicates_settings_but_not_shortcut_or_midi_and_shares_the_file() {
    let mut r = rig();
    r.ctl.set_pad_shortcut(1, Some("W".into())).unwrap();
    r.ctl.set_pad_midi(1, Some(9)).unwrap();
    r.ctl.set_pad_fades(1, 100, 200).unwrap();
    r.ctl.move_pad(1, 3, PadMoveMode::Copy).unwrap();
    let pads = r.reopen(0);
    assert_eq!(pads[3].path, Some(r.file("b.wav")));
    assert_eq!((pads[3].fade_in_ms, pads[3].fade_out_ms), (100, 200));
    assert_eq!((pads[3].keyboard_shortcut.clone(), pads[3].midi_note), (None, None));
    assert_eq!(pads[1].keyboard_shortcut.as_deref(), Some("W"));
    // the original keeps the shared file: clearing the copy leaves it in place
    r.ctl.clear_pad(3).unwrap();
    assert!(Path::new(&r.file("b.wav")).exists());
}

#[test]
fn move_errors_and_volume_saves_follow_the_pad() {
    let mut r = rig();
    assert_eq!(r.ctl.move_pad(1, 1, PadMoveMode::Swap), Err(CtlError::InvalidValue));
    assert_eq!(r.ctl.move_pad(1, 99, PadMoveMode::Swap), Err(CtlError::InvalidIndex));
    assert_eq!(r.ctl.move_pad(99, 1, PadMoveMode::Copy), Err(CtlError::InvalidIndex));
    r.ctl.update_pad_volume(1, 0.3).unwrap();
    r.ctl.update_pad_volume(1, 0.6).unwrap(); // throttled: still pending
    r.ctl.move_pad(1, 3, PadMoveMode::Swap).unwrap();
    r.ctl.update_pad_volume(1, 0.1).unwrap(); // the pad now at 1 (c.wav)
    r.ctl.flush_pending();
    let pads = r.reopen(0);
    assert_eq!(pads[3].volume, 0.6);
    assert_eq!(pads[1].volume, 0.1);
}

#[test]
fn follow_uses_the_moved_pads_new_index() {
    let mut r = rig();
    trim_short(&mut r, &[0]);
    r.ctl.set_pad_follow(0, true).unwrap();
    r.play(0);
    r.ctl.move_pad(0, 2, PadMoveMode::Swap).unwrap(); // a.wav now at 2; next is 3
    r.advance(fr(0.25));
    r.until("pad 3 follows", |r| r.state(3) == PadState::Playing);
    assert_eq!(r.state(1), PadState::Stopped);
}

// ---- bank navigation ----

#[test]
fn next_and_prev_bank_clamp_without_wrapping() {
    let mut r = rig();
    assert!(!r.ctl.prev_bank());
    assert!(r.ctl.next_bank());
    assert!(r.ctl.next_bank());
    assert_eq!(r.ctl.state_snapshot().active_bank, 2);
    assert!(!r.ctl.next_bank());
    assert!(r.ctl.prev_bank());
    assert_eq!(r.ctl.state_snapshot().active_bank, 1);
}

#[test]
fn bank_switch_stops_audio() {
    let mut r = rig();
    r.play(0);
    assert!(r.ctl.next_bank());
    r.settle();
    r.advance(480);
    r.until("stopped", |r| r.voices() == 0);
}
