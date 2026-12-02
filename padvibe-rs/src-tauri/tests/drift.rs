//! Cross-device ring: synthetic writer and reader clocks with drift, simulated in virtual time.
use padvibe_lib::audio::drift::{drift_ring, DRIFT_TARGET_S};

struct Run {
    underruns_after_settle: u64,
    dropped: u64,
    fill_s: f64,
    corr: f64,
    max_jump: f32,
}

/// Writer at `in_rate * (1 + drift)` in `wb`-frame blocks, reader at `out_rate` in `rb`-frame
/// blocks, for `secs`; the source is a 100 Hz sine at the writer's nominal rate. Stats after
/// `settle` seconds.
fn simulate(in_rate: u32, out_rate: u32, drift: f64, wb: usize, rb: usize, secs: f64, settle: f64) -> Run {
    let (mut w, mut r) = drift_ring(in_rate as usize);
    r.set_rates(in_rate, out_rate, DRIFT_TARGET_S);
    let true_in = in_rate as f64 * (1.0 + drift);
    let (mut tw, mut tr) = (0.0f64, 0.0f64);
    let (mut n_in, mut prev) = (0u64, None::<f32>);
    let mut out = vec![0.0f32; rb * 2];
    let (mut base_underruns, mut max_jump) = (None, 0.0f32);
    while tr < secs {
        if tw <= tr {
            for _ in 0..wb {
                let s = (2.0 * std::f64::consts::PI * 100.0 * n_in as f64 / in_rate as f64).sin() as f32 * 0.5;
                w.push_frame(s, -s);
                n_in += 1;
            }
            tw += wb as f64 / true_in;
        } else {
            r.read(&mut out, rb);
            tr += rb as f64 / out_rate as f64;
            if tr > settle {
                base_underruns.get_or_insert(r.underruns());
                for f in out.chunks_exact(2) {
                    assert!((f[0] + f[1]).abs() < 1e-6, "channels swapped or misaligned");
                    if let Some(p) = prev {
                        max_jump = max_jump.max((f[0] - p).abs());
                    }
                    prev = Some(f[0]);
                }
            }
        }
    }
    Run { underruns_after_settle: r.underruns() - base_underruns.unwrap_or(0), dropped: w.dropped_frames(), fill_s: r.fill_s(), corr: r.correction(), max_jump }
}

fn check(run: &Run, drift: f64, fill_tol: f64) {
    assert_eq!(run.underruns_after_settle, 0, "underruns after settling");
    assert_eq!(run.dropped, 0, "writer overflowed");
    assert!((run.fill_s - DRIFT_TARGET_S).abs() < fill_tol, "fill {} s, target {DRIFT_TARGET_S}", run.fill_s);
    assert!((run.corr - drift).abs() < 0.0005, "correction {} for drift {drift}", run.corr);
    // A 100 Hz sine at 0.5 moves at most ~0.0066 per sample at 48 kHz: no gaps or skips.
    assert!(run.max_jump < 0.01, "discontinuity {}", run.max_jump);
}

#[test]
fn locks_onto_plus_and_minus_100_ppm() {
    for drift in [100e-6, -100e-6] {
        check(&simulate(48000, 48000, drift, 256, 256, 40.0, 20.0), drift, 0.002);
    }
}

#[test]
fn locks_onto_plus_and_minus_one_percent() {
    // At exactly the +-1% limit the integrator saturates and the fill settles a few ms off target.
    for drift in [0.01, -0.01] {
        check(&simulate(48000, 48000, drift, 480, 256, 60.0, 30.0), drift, 0.010);
    }
}

#[test]
fn converts_between_nominal_rates_with_drift() {
    // 44.1 kHz writer (another device) into a 48 kHz reader.
    check(&simulate(44100, 48000, 200e-6, 441, 512, 40.0, 20.0), 200e-6, 0.002);
}

#[test]
fn silent_until_primed_then_plays() {
    let (mut w, mut r) = drift_ring(4800);
    r.set_rates(48000, 48000, DRIFT_TARGET_S);
    let mut out = vec![1.0f32; 512];
    for _ in 0..1000 {
        w.push_frame(0.25, 0.25);
    }
    r.read(&mut out, 256); // 1000 < 1920 frames: not primed
    assert!(out.iter().all(|s| *s == 0.0));
    for _ in 0..2000 {
        w.push_frame(0.25, 0.25);
    }
    r.read(&mut out, 256);
    assert!(out.iter().all(|s| *s == 0.25));
    assert!((r.fill_frames() as i64 - 1920 + 256).abs() <= 2, "skips the excess down to the target");
}

#[test]
fn dry_ring_counts_an_underrun_and_full_ring_counts_drops() {
    let (mut w, mut r) = drift_ring(2000);
    r.set_rates(48000, 48000, DRIFT_TARGET_S);
    for _ in 0..2001 {
        w.push_frame(0.5, 0.5);
    }
    assert_eq!(w.dropped_frames(), 1);
    let mut out = vec![0.0f32; 4096];
    r.read(&mut out, 2048); // primes at 1920 then runs dry
    assert_eq!(r.underruns(), 1);
    assert!(out[..2 * 1900].iter().all(|s| *s == 0.5));
    assert!(out[2 * 1990..].iter().all(|s| *s == 0.0));
}
