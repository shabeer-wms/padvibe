//! Program bus DSP: limiter, gain, meters, talkover ducking, inputs, remotes, tap overruns.
use std::sync::Arc;

use padvibe_lib::audio::drift::{drift_ring, DriftWriter, DRIFT_TARGET_S};
use padvibe_lib::audio::program::{Ducker, InputBus, InputConfig, InputCtl, ProgramBus, ProgramCtl, Remote, DUCK_ATTACK_S, DUCK_RELEASE_S};
use rtrb::Consumer;

const RATE: u32 = 48000;
const BLOCK: usize = 256;

fn close(a: f32, b: f32, tol: f32) {
    assert!((a - b).abs() < tol, "{a} != {b}");
}

fn bus() -> (ProgramBus, Consumer<f32>, Arc<ProgramCtl>) {
    let ctl = Arc::new(ProgramCtl::default());
    let (b, tap) = ProgramBus::new(RATE, ctl.clone());
    (b, tap, ctl)
}

fn input_cfg(talkover: bool) -> InputConfig {
    InputConfig { id: 1, device_name: "Mic".into(), channels: (0, None), volume: 1.0, mute: false, to_program: true, monitor: false, talkover }
}

/// An input fed straight from a writer at the bus rate.
fn input(cfg: &InputConfig) -> (InputBus, DriftWriter, Arc<InputCtl>) {
    let ctl = Arc::new(InputCtl::default());
    ctl.apply(cfg);
    let (w, mut r) = drift_ring(RATE as usize);
    r.set_rates(RATE, RATE, DRIFT_TARGET_S);
    (InputBus::new(cfg.id, r, ctl.clone(), RATE), w, ctl)
}

/// Runs `blocks` blocks of constant music `m`, feeding the input writer (if any) `x` each block;
/// returns the last Program frame from the tap and the last monitor block.
fn run(b: &mut ProgramBus, tap: &mut Consumer<f32>, m: f32, feed: Option<(&mut DriftWriter, f32)>, blocks: usize) -> ([f32; 2], Vec<f32>) {
    let mut feed = feed;
    let (mut out, mut last) = (vec![0.0f32; BLOCK * 2], [0.0; 2]);
    for _ in 0..blocks {
        if let Some((w, x)) = feed.as_mut() {
            for _ in 0..BLOCK {
                w.push_frame(*x, *x);
            }
        }
        let mut music = vec![m; BLOCK * 2];
        out.fill(0.0);
        b.process(&mut music, &mut out, 2);
        // Read like the encoder does, so the tap never fills.
        while let (Ok(l), Ok(r)) = (tap.pop(), tap.pop()) {
            last = [l, r];
        }
    }
    (last, out)
}

#[test]
fn limiter_gain_and_meters() {
    let (mut b, mut tap, ctl) = bus();
    let (last, _) = run(&mut b, &mut tap, 2.0, None, 4);
    close(last[0], 2.0f32.tanh(), 1e-6);
    close(ctl.peaks()[0], 2.0f32.tanh(), 1e-6);
    close(ctl.peaks()[1], 2.0f32.tanh(), 1e-6);
    ctl.set_volume(0.25);
    let (last, _) = run(&mut b, &mut tap, 2.0, None, 20); // 10 ms smoothing settles
    close(last[0], 0.5f32.tanh(), 1e-4);
    ctl.set_volume(f32::NAN); // ignored
    assert_eq!(ctl.volume(), 0.25);
    ctl.set_duck_db(-90.0);
    assert_eq!(ctl.duck_db(), -30.0);
}

#[test]
fn program_volume_glides_instead_of_stepping() {
    let (mut b, mut tap, ctl) = bus();
    run(&mut b, &mut tap, 0.5, None, 2);
    ctl.set_volume(0.0);
    let mut music = vec![0.5f32; BLOCK * 2];
    b.process(&mut music, &mut vec![0.0; BLOCK * 2], 2);
    assert!(music[0] > 0.4 && music[0] < 0.5f32.tanh(), "first sample barely moves: {}", music[0]);
    assert!(music[BLOCK * 2 - 2] < music[0], "falls across the block");
}

#[test]
fn ducker_attack_50ms_and_release_600ms() {
    let floor = 10f32.powf(-12.0 / 20.0);
    let mut d = Ducker::new(RATE);
    let at = |s: f32| (s * RATE as f32) as usize;
    for _ in 0..at(DUCK_ATTACK_S) {
        d.next(true, floor);
    }
    close(d.gain(), floor + (1.0 - floor) * (-1f32).exp(), 2e-3); // one time constant
    for _ in 0..at(0.5) {
        d.next(true, floor);
    }
    close(d.gain(), floor, 1e-4);
    for _ in 0..at(DUCK_RELEASE_S) {
        d.next(false, floor);
    }
    close(d.gain(), 1.0 - (1.0 - floor) * (-1f32).exp(), 2e-3);
    for _ in 0..at(6.0) {
        d.next(false, floor);
    }
    assert_eq!(d.gain(), 1.0);
}

#[test]
fn talkover_ducks_music_only_by_duck_db() {
    let duck = 10f32.powf(-12.0 / 20.0);
    // Talking at -20 dBFS: music ducked, the voice itself is not.
    let (mut b, mut tap, _) = bus();
    let (i, mut w, ctl) = input(&input_cfg(true));
    b.add_input(i).ok().unwrap();
    let (last, _) = run(&mut b, &mut tap, 0.2, Some((&mut w, 0.1)), 300); // 1.6 s
    close(last[0], (0.2 * duck + 0.1f32).tanh(), 1e-3);
    close(ctl.level()[0], 0.1, 1e-6);
    // Released 600 ms (x6 time constants) after the voice stops.
    let (last, _) = run(&mut b, &mut tap, 0.2, Some((&mut w, 0.0)), 1200);
    close(last[0], 0.2f32.tanh(), 1e-3);

    // A non-talkover input, one below -40 dBFS and a muted one never duck.
    for (cfg, x, expect) in [
        (input_cfg(false), 0.1, 0.3f32),
        (input_cfg(true), 0.005, 0.205),
        (InputConfig { mute: true, ..input_cfg(true) }, 0.1, 0.2),
    ] {
        let (mut b, mut tap, _) = bus();
        let (i, mut w, _) = input(&cfg);
        b.add_input(i).ok().unwrap();
        let (last, _) = run(&mut b, &mut tap, 0.2, Some((&mut w, x)), 300);
        close(last[0], expect.tanh(), 1e-3);
    }
}

#[test]
fn duck_db_setting_sets_the_depth() {
    let (mut b, mut tap, ctl) = bus();
    ctl.set_duck_db(-30.0);
    let (i, mut w, _) = input(&input_cfg(true));
    b.add_input(i).ok().unwrap();
    let (last, _) = run(&mut b, &mut tap, 0.5, Some((&mut w, 0.1)), 300);
    close(last[0], (0.5 * 10f32.powf(-1.5) + 0.1f32).tanh(), 1e-3);
}

#[test]
fn input_flags_route_to_program_and_monitor_with_fader_and_prefader_meter() {
    let cfg = InputConfig { volume: 0.5, to_program: false, monitor: true, ..input_cfg(false) };
    let (mut b, mut tap, _) = bus();
    let (i, mut w, ctl) = input(&cfg);
    b.add_input(i).ok().unwrap();
    let (last, out) = run(&mut b, &mut tap, 0.0, Some((&mut w, 0.4)), 40);
    assert_eq!(last, [0.0, 0.0], "not sent to Program");
    close(out[out.len() - 2], 0.2, 1e-5); // monitored, post-fader (master/limiter come later)
    close(ctl.level()[0], 0.4, 1e-6); // meter is pre-fader
    ctl.apply(&InputConfig { to_program: true, monitor: false, ..cfg });
    let (last, out) = run(&mut b, &mut tap, 0.0, Some((&mut w, 0.4)), 40);
    close(last[0], 0.2f32.tanh(), 1e-5);
    assert!(out.iter().all(|s| *s == 0.0));
    assert!(b.remove_input(1).is_some());
    assert!(b.remove_input(1).is_none());
}

#[test]
fn stereo_pair_keeps_its_sides() {
    let (mut b, mut tap, _) = bus();
    let (i, mut w, _) = input(&input_cfg(false));
    b.add_input(i).ok().unwrap();
    for _ in 0..40 {
        for _ in 0..BLOCK {
            w.push_frame(0.3, -0.1);
        }
        b.process(&mut vec![0.0; BLOCK * 2], &mut vec![0.0; BLOCK * 2], 2);
    }
    let all: Vec<f32> = std::iter::from_fn(|| tap.pop().ok()).collect();
    close(all[all.len() - 2], 0.3f32.tanh(), 1e-5);
    close(all[all.len() - 1], (-0.1f32).tanh(), 1e-5);
}

#[test]
fn remote_sends_are_music_and_get_ducked() {
    let duck = 10f32.powf(-12.0 / 20.0);
    let (mut b, tap, _) = bus();
    let (mut rw, mut rr) = drift_ring(RATE as usize);
    rr.set_rates(RATE, RATE, DRIFT_TARGET_S);
    b.add_remote(Remote { serial: 7, reader: rr }).ok().unwrap();
    let (i, mut w, _) = input(&input_cfg(true));
    b.add_input(i).ok().unwrap();
    let mut music = vec![0.0f32; BLOCK * 2];
    for _ in 0..300 {
        for _ in 0..BLOCK {
            rw.push_frame(0.2, 0.2);
            w.push_frame(0.1, 0.1);
        }
        music.fill(0.0);
        b.process(&mut music, &mut vec![0.0; BLOCK * 2], 2);
    }
    close(music[BLOCK * 2 - 2], (0.2 * duck + 0.1f32).tanh(), 1e-3);
    assert!(b.remove_remote(7).is_some());
    drop(tap);
}

#[test]
fn tap_overrun_drops_and_counts_without_blocking() {
    let (mut b, tap, ctl) = bus();
    let blocks = 3 * RATE as usize / BLOCK; // 3 s into a 2 s ring nobody reads
    let mut out = vec![0.0f32; BLOCK * 2];
    for _ in 0..blocks {
        b.process(&mut vec![0.1; BLOCK * 2], &mut out, 2);
    }
    let written = (blocks * BLOCK) as u64;
    assert_eq!(tap.slots() as u64, 2 * RATE as u64 * 2, "ring full");
    assert_eq!(ctl.overruns(), written - 2 * RATE as u64);
}
