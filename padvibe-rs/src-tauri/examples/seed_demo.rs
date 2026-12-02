//! Dev helper: a scratch data dir with six generated sounds on pads Q W E R T Y.
//!
//! `cargo run --example seed_demo -- /tmp/padvibe-demo`, then start the app with
//! `PADVIBE_DATA_DIR=/tmp/padvibe-demo`. Rewrites the "Demo" bank (first tab) and the sounds;
//! other banks in that dir are left alone.

use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use padvibe_lib::model::{Pad, PadGroup};
use padvibe_lib::paths::library_dir_in;
use padvibe_lib::storage::Storage;

const RATE: u32 = 44_100;

/// xorshift noise in -1..1 (no rand dependency).
struct Noise(u32);
impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// `f(t, n)` per sample -> (left, right), written as 16-bit stereo.
fn write(path: &Path, seconds: f32, mut f: impl FnMut(f32, &mut Noise) -> (f32, f32)) {
    let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).expect("create wav");
    let mut noise = Noise(0x1234_5678);
    for i in 0..(seconds * RATE as f32) as usize {
        let (l, r) = f(i as f32 / RATE as f32, &mut noise);
        for s in [l, r] {
            w.write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).expect("write sample");
        }
    }
    w.finalize().expect("finish wav");
}

fn mono(s: f32) -> (f32, f32) {
    (s, s)
}

fn sounds(lib: &Path) -> Vec<(&'static str, PathBuf)> {
    let p = |n: &str| lib.join(n);
    // Kick: a falling sine with a fast decay.
    let mut phase = 0.0;
    write(&p("kick.wav"), 0.45, |t, _| {
        phase += (50.0 + 110.0 * (-t * 25.0).exp()) / RATE as f32;
        mono((phase * TAU).sin() * (-t * 9.0).exp() * 0.9)
    });
    // Snare: noise plus a 190 Hz body.
    write(&p("snare.wav"), 0.3, |t, n| mono((n.next() * 0.6 + (t * 190.0 * TAU).sin() * 0.4) * (-t * 18.0).exp() * 0.8));
    // Clap: three short noise bursts.
    write(&p("clap.wav"), 0.25, |t, n| {
        let env: f32 = [0.0, 0.012, 0.024].iter().map(|s| if t >= *s { (-(t - s) * 60.0).exp() } else { 0.0 }).sum();
        mono(n.next() * env.min(1.0) * 0.7)
    });
    // Bell: inharmonic partials, long decay.
    write(&p("bell.wav"), 2.5, |t, _| {
        let s = [(880.0, 1.0), (2380.0, 0.4), (3760.0, 0.2)].iter().map(|(f, a)| (t * f * TAU).sin() * a).sum::<f32>();
        mono(s * (-t * 2.2).exp() * 0.35)
    });
    // Rise: filtered-feeling noise and a rising tone over 3 s, panned left to right.
    let mut ph = 0.0;
    write(&p("rise.wav"), 3.0, |t, n| {
        ph += (200.0 + 600.0 * t / 3.0) / RATE as f32;
        let s = ((ph * TAU).sin() * 0.5 + n.next() * 0.15) * (t / 3.0) * 0.6;
        (s * (1.0 - t / 3.0), s * (t / 3.0))
    });
    // Ambience: 30 s quiet chord; integer-Hz partials and a 0.1 Hz swell loop seamlessly.
    write(&p("ambience_loop.wav"), 30.0, |t, _| {
        let swell = 0.75 + 0.25 * (t * 0.1 * TAU).sin();
        let l = [110.0, 165.0, 220.0].iter().map(|f| (t * f * TAU).sin()).sum::<f32>();
        let r = [110.0, 138.0, 277.0].iter().map(|f| (t * f * TAU).sin()).sum::<f32>();
        (l * swell * 0.05, r * swell * 0.05)
    });
    vec![
        ("Kick", p("kick.wav")),
        ("Snare", p("snare.wav")),
        ("Clap", p("clap.wav")),
        ("Bell", p("bell.wav")),
        ("Rise", p("rise.wav")),
        ("Ambience", p("ambience_loop.wav")),
    ]
}

fn main() -> ExitCode {
    let Some(dir) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("usage: cargo run --example seed_demo -- <data dir>");
        return ExitCode::from(2);
    };
    let lib = library_dir_in(&dir);
    if let Err(e) = std::fs::create_dir_all(&lib) {
        eprintln!("seed_demo: cannot create {}: {e}", lib.display());
        return ExitCode::from(1);
    }
    let storage = match Storage::open(&dir) {
        Ok((s, _)) => s,
        Err(e) => {
            eprintln!("seed_demo: cannot open the database in {}: {e}", dir.display());
            return ExitCode::from(1);
        }
    };
    let keys = ["Q", "W", "E", "R", "T", "Y"];
    let mut pads: Vec<Pad> = sounds(&lib)
        .into_iter()
        .zip(keys)
        .map(|((name, path), key)| Pad {
            name: name.into(),
            path: Some(path.to_string_lossy().into_owned()),
            keyboard_shortcut: Some(key.into()),
            ..Pad::default()
        })
        .collect();
    let amb = pads.len() - 1;
    pads[amb].is_background = true;
    pads[amb].is_looping = true;
    pads[amb].volume = 0.6;
    pads.extend((pads.len() + 1..=8).map(Pad::empty)); // two empty pads to try assigning
    let group = PadGroup { id: "default".into(), name: "Demo".into(), pads };
    if let Err(e) = storage.save_group(&group, 0) {
        eprintln!("seed_demo: cannot save the bank: {e}");
        return ExitCode::from(1);
    }
    println!("seed_demo: {} pads in {} (sounds in {})", group.pads.len(), dir.display(), lib.display());
    println!("run: PADVIBE_DATA_DIR={} ./ui/node_modules/.bin/tauri dev   (from padvibe-rs/)", dir.display());
    ExitCode::SUCCESS
}
