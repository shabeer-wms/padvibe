//! Plays a 440 Hz tone for one second on the default output device through `CpalSinkFactory`.
//! `cargo run --example beep`. Exits 1 with a message when there is no usable device.

use std::f32::consts::TAU;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;

use padvibe_lib::audio::cpal_sink::CpalSinkFactory;
use padvibe_lib::audio::sink::SinkFactory;

fn main() -> ExitCode {
    let factory = CpalSinkFactory;
    let Some(name) = factory.default_name() else {
        eprintln!("beep: no audio output device found");
        return ExitCode::from(1);
    };
    // Rate and channels are known once the stream is open; silence until then.
    let (rate, channels) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    let (r, c) = (rate.clone(), channels.clone());
    let mut phase = 0.0f32;
    let render = Box::new(move |out: &mut [f32]| {
        let (rate, ch) = (r.load(Relaxed), c.load(Relaxed) as usize);
        if rate == 0 || ch == 0 {
            out.fill(0.0);
            return;
        }
        for frame in out.chunks_mut(ch) {
            frame.fill((phase * TAU).sin() * 0.2);
            phase = (phase + 440.0 / rate as f32).fract();
        }
    });
    match factory.open(&name, 256, None, None, render) {
        Ok(sink) => {
            rate.store(sink.sample_rate(), Relaxed);
            channels.store(sink.channels() as u32, Relaxed);
            println!("beep: 440 Hz on \"{name}\" ({} Hz, {} channels)", sink.sample_rate(), sink.channels());
            std::thread::sleep(Duration::from_secs(1));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("beep: cannot open \"{name}\": {e}");
            ExitCode::from(1)
        }
    }
}
