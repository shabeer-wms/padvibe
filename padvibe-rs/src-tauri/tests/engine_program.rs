//! Engine-level Program bus, live inputs and cue copies, against the null sink.
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use padvibe_lib::audio::engine::{CueRoute, Engine, EngineEvent, EngineHandle, EngineSettings, PlayRequest};
use padvibe_lib::audio::program::InputConfig;
use padvibe_lib::audio::sink::{NullSinkFactory, SinkFactory};
use rtrb::Consumer;

const RATE: usize = 48000;
const MAIN: &str = "Main";

struct Rig {
    sink: Arc<NullSinkFactory>,
    h: EngineHandle,
    ev: Receiver<EngineEvent>,
    dir: tempfile::TempDir,
}

fn rig() -> Rig {
    let sink = Arc::new(NullSinkFactory::new(&[(MAIN, 48000, 2), ("Dante", 48000, 4), ("Phones", 48000, 4)]).with_inputs(&[("Mic", 48000, 4)]));
    let h = Engine::start(sink.clone() as Arc<dyn SinkFactory>, EngineSettings::default()).unwrap();
    h.select_device(Some(MAIN.into()));
    let ev = h.events();
    Rig { sink, h, ev, dir: tempfile::tempdir().unwrap() }
}

fn close(a: f32, b: f32, tol: f32) {
    assert!((a - b).abs() < tol, "{a} != {b}");
}

impl Rig {
    fn wav(&self, name: &str, value: f32) -> String {
        let path = self.dir.path().join(name);
        let spec = hound::WavSpec { channels: 1, sample_rate: RATE as u32, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        for _ in 0..RATE * 4 {
            w.write_sample(value).unwrap();
        }
        w.finalize().unwrap();
        path.to_string_lossy().into_owned()
    }

    /// Next event matching `want` within 2 s while pumping every output (empty blocks).
    fn wait(&self, what: &str, want: impl Fn(&EngineEvent) -> bool) -> EngineEvent {
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            for d in [MAIN, "Dante", "Phones"] {
                self.sink.pump(d, 0);
            }
            if let Ok(e) = self.ev.recv_timeout(Duration::from_millis(1)) {
                if want(&e) {
                    return e;
                }
            }
        }
        panic!("no {what} within 2 s");
    }

    /// Pumps until the Phones device plays something (2 s); returns that block.
    fn phones_sound(&self) -> Vec<f32> {
        let end = Instant::now() + Duration::from_secs(2);
        loop {
            self.sink.pump(MAIN, 256);
            let b = self.sink.pump("Phones", 256);
            if b.iter().any(|s| *s != 0.0) {
                return b;
            }
            assert!(Instant::now() < end, "Phones stays silent");
            std::thread::yield_now();
        }
    }

    fn started(&self, id: u64) {
        self.wait("VoiceStarted", |e| matches!(e, EngineEvent::VoiceStarted { voice, .. } if *voice == id));
    }

    /// Both starts, in whichever order they arrive.
    fn started_both(&self, a: u64, b: u64) {
        let mut seen = 0;
        while seen < 2 {
            self.wait("VoiceStarted", |e| matches!(e, EngineEvent::VoiceStarted { voice, .. } if *voice == a || *voice == b));
            seen += 1;
        }
    }

    fn tap(&self) -> Consumer<f32> {
        if let Some((tap, rate)) = self.h.program_tap() {
            assert_eq!(rate, RATE as u32);
            return tap;
        }
        self.wait("ProgramTapReady", |e| matches!(e, EngineEvent::ProgramTapReady { .. }));
        self.h.program_tap().expect("tap after ProgramTapReady").0
    }

    /// Pumps `blocks` 256-frame blocks on the main device (and `also`, plus `mic` frames into
    /// the Mic input each block); returns the last main block.
    fn run(&self, blocks: usize, also: &[&str], mic: Option<[f32; 4]>) -> Vec<f32> {
        let mut last = Vec::new();
        let frames: Vec<f32> = mic.map(|f| f.repeat(256)).unwrap_or_default();
        for _ in 0..blocks {
            if mic.is_some() {
                self.sink.pump_input("Mic", &frames);
            }
            for d in also {
                self.sink.pump(d, 256);
            }
            last = self.sink.pump(MAIN, 256);
        }
        last
    }
}

/// The newest stereo frame in the tap (drains it).
fn newest(tap: &mut Consumer<f32>) -> [f32; 2] {
    let mut last = [f32::NAN; 2];
    while let (Ok(l), Ok(r)) = (tap.pop(), tap.pop()) {
        last = [l, r];
    }
    last
}

fn req(path: &str) -> PlayRequest {
    PlayRequest { path: path.into(), volume: 1.0, filter_hz: 20000.0, ..Default::default() }
}

#[test]
fn only_voices_sent_to_program_reach_it_at_their_send_gain() {
    let r = rig();
    let (a, b) = (r.wav("a.wav", 0.3), r.wav("b.wav", 0.1));
    let va = r.h.play(PlayRequest { to_program: true, program_gain: 0.5, ..req(&a) });
    let vb = r.h.play(req(&b));
    r.started_both(va, vb);
    let mut tap = r.tap();
    let out = r.run(10, &[], None);
    close(out[out.len() - 2], 0.4f32.tanh(), 1e-5); // the monitor mix has both, at their volumes
    let p = newest(&mut tap);
    close(p[0], 0.15f32.tanh(), 1e-5); // Program: only a, at its send gain
    close(p[1], 0.15f32.tanh(), 1e-5);
    close(r.h.snapshot().program_peak[0], 0.15f32.tanh(), 1e-5);

    // Sends switch live and smoothly; the Program fader scales the bus.
    r.h.set_program_send(&b, true, 1.0);
    r.h.set_program_volume(0.5);
    std::thread::sleep(Duration::from_millis(30));
    r.run(20, &[], None);
    close(newest(&mut tap)[0], (0.25f32 * 0.5).tanh(), 1e-4);
    r.h.set_program_send(&a, false, 0.5);
    r.h.set_program_send(&b, false, 1.0);
    std::thread::sleep(Duration::from_millis(50));
    r.run(40, &[], None);
    assert!(newest(&mut tap).iter().all(|s| s.abs() < 1e-5));
    assert_eq!(r.h.program_overruns(), 0);
}

#[test]
fn a_voice_on_another_device_reaches_program_through_the_drift_ring() {
    let r = rig();
    let d = r.wav("d.wav", 0.2);
    let mut tap = r.tap();
    let v = r.h.play(PlayRequest { device_name: Some("Dante".into()), to_program: true, program_gain: 1.0, ..req(&d) });
    r.started(v);
    r.run(40, &["Dante"], None); // 40 ms priming, then steady
    close(newest(&mut tap)[0], 0.2f32.tanh(), 1e-4);
    let main = r.run(1, &["Dante"], None);
    assert!(main.iter().all(|s| *s == 0.0), "the main (monitor) output does not carry it");
}

#[test]
fn live_input_stereo_pair_on_a_four_channel_device() {
    let r = rig();
    let mut tap = r.tap();
    r.h.set_input(InputConfig {
        id: 9,
        device_name: "Mic".into(),
        channels: (2, Some(3)),
        volume: 0.5,
        mute: false,
        to_program: true,
        monitor: true,
        talkover: false,
    });
    r.wait("InputStatus ok", |e| *e == EngineEvent::InputStatus { id: 9, ok: true });
    let out = r.run(40, &[], Some([0.9, 0.9, 0.4, -0.2]));
    let p = newest(&mut tap);
    close(p[0], 0.2f32.tanh(), 1e-4);
    close(p[1], (-0.1f32).tanh(), 1e-4);
    close(out[out.len() - 2], 0.2f32.tanh(), 1e-4); // monitored on the main output
    let s = r.h.snapshot();
    assert_eq!(s.inputs.len(), 1);
    assert!(s.inputs[0].ok);
    close(s.inputs[0].level[0], 0.4, 1e-6);
    close(s.inputs[0].level[1], 0.2, 1e-6);
    // A fader-only change applies without reopening the stream.
    r.h.set_input(InputConfig { id: 9, device_name: "Mic".into(), channels: (2, Some(3)), volume: 1.0, mute: false, to_program: true, monitor: false, talkover: false });
    std::thread::sleep(Duration::from_millis(30));
    let out = r.run(30, &[], Some([0.9, 0.9, 0.4, -0.2]));
    close(newest(&mut tap)[0], 0.4f32.tanh(), 1e-4);
    assert!(out.iter().all(|s| *s == 0.0));
    assert_eq!(r.sink.inputs_open("Mic"), 1);
    r.h.remove_input(9);
    let end = Instant::now() + Duration::from_secs(2);
    while r.sink.inputs_open("Mic") > 0 {
        assert!(Instant::now() < end, "input stream not closed");
        std::thread::yield_now();
    }
    assert!(r.h.snapshot().inputs.is_empty());
}

#[test]
fn talkover_input_ducks_pad_sends() {
    let r = rig();
    let m = r.wav("music.wav", 0.4);
    let mut tap = r.tap();
    r.h.set_duck_db(-12.0);
    r.h.set_input(InputConfig { id: 1, device_name: "Mic".into(), channels: (0, None), volume: 1.0, mute: false, to_program: true, monitor: false, talkover: true });
    r.wait("InputStatus ok", |e| *e == EngineEvent::InputStatus { id: 1, ok: true });
    let v = r.h.play(PlayRequest { to_program: true, program_gain: 1.0, ..req(&m) });
    r.started(v);
    r.run(300, &[], Some([0.1; 4])); // 1.6 s of talking
    let duck = 10f32.powf(-12.0 / 20.0);
    close(newest(&mut tap)[0], (0.4 * duck + 0.1f32).tanh(), 1e-3);
}

#[test]
fn input_device_loss_shows_no_signal_and_refresh_reconnects() {
    let r = rig();
    let cfg = InputConfig { id: 3, device_name: "Mic".into(), channels: (0, None), volume: 1.0, mute: false, to_program: true, monitor: false, talkover: false };
    r.h.set_input(cfg.clone());
    r.wait("InputStatus ok", |e| *e == EngineEvent::InputStatus { id: 3, ok: true });
    r.sink.lose_input("Mic");
    r.wait("InputStatus lost", |e| *e == EngineEvent::InputStatus { id: 3, ok: false });
    assert!(!r.h.snapshot().inputs[0].ok);
    r.h.refresh_devices();
    r.wait("InputStatus back", |e| *e == EngineEvent::InputStatus { id: 3, ok: true });
    assert_eq!(r.sink.inputs_open("Mic"), 1);
    // A device that does not exist is "No signal" at once.
    r.h.set_input(InputConfig { id: 4, device_name: "Nope".into(), ..cfg });
    r.wait("InputStatus missing", |e| *e == EngineEvent::InputStatus { id: 4, ok: false });
    assert_eq!(r.h.input_devices().iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Mic"]);
}

#[test]
fn cue_copy_plays_prefader_on_the_cue_channels_and_is_silent_in_events() {
    let r = rig();
    let p = r.wav("deck.wav", 0.3);
    let cue = CueRoute { device: "Phones".into(), channels: Some(vec![2, 3]) };
    let v = r.h.play(PlayRequest { volume: 0.5, cue: Some(cue.clone()), ..req(&p) });
    r.started(v);
    r.phones_sound(); // past the 10 ms anti-click fade-in below
    r.run(4, &["Phones"], None);
    let f = r.sink.pump("Phones", 256);
    let f = &f[f.len() - 4..];
    assert_eq!((f[0], f[1]), (0.0, 0.0));
    close(f[2], 0.3f32.tanh(), 1e-5); // unity: the deck fader does not touch the cue
    r.h.set_volume(&p, 0.1);
    std::thread::sleep(Duration::from_millis(30));
    r.run(4, &["Phones"], None);
    let f = r.sink.pump("Phones", 256);
    close(f[f.len() - 1], 0.3f32.tanh(), 1e-5);
    assert_eq!(r.h.snapshot().voices.len(), 1, "the copy is not listed");

    // Cue off: the copy goes silently; on again: a new copy at the voice's position.
    r.h.set_cue(&p, None);
    std::thread::sleep(Duration::from_millis(30));
    r.run(2, &["Phones"], None);
    assert!(r.sink.pump("Phones", 256).iter().all(|s| *s == 0.0));
    r.h.set_cue(&p, Some(cue));
    r.phones_sound();

    // Stop: one VoiceFinished (the voice's), the copy stops with it.
    r.h.stop_path(&p);
    match r.wait("VoiceFinished", |e| !matches!(e, EngineEvent::DevicesChanged | EngineEvent::OutputRate(_))) {
        EngineEvent::VoiceFinished { voice, .. } => assert_eq!(voice, v),
        e => panic!("unexpected {e:?}"),
    }
    std::thread::sleep(Duration::from_millis(30));
    r.run(2, &["Phones"], None);
    assert!(r.sink.pump("Phones", 256).iter().all(|s| *s == 0.0));
    assert!(r.ev.try_recv().is_err(), "no event for the copy");
}
