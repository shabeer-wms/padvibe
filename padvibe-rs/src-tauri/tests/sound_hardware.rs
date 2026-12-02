//! Sound Hardware: main channel pair, booth, per-deck outputs, one stream per device, sample-rate
//! fallback and a busy (second ASIO) driver. Null audio devices, real engine and controller.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use padvibe_lib::audio::engine::{CueRoute, Engine, EngineEvent, EngineHandle, EngineSettings, PlayRequest};
use padvibe_lib::audio::program::InputConfig;
use padvibe_lib::audio::sink::{NullSinkFactory, SinkFactory};
use padvibe_lib::clock::{Clock, ManualClock};
use padvibe_lib::controller::{Controller, CtlError};
use padvibe_lib::snapshot::{Emitter, RecordingEmitter};
use padvibe_lib::storage::Storage;

const MAIN: &str = "Main";
const PHONES: &str = "Phones";
const OTHER: &str = "ASIO: Other";
const RATE: u32 = 48000;
const V: f32 = 0.25;
const BLOCK: usize = 480;

fn write_wav(path: &Path) {
    let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..RATE * 4 {
        w.write_sample(V).unwrap();
    }
    w.finalize().unwrap();
}

fn factory() -> NullSinkFactory {
    NullSinkFactory::new(&[(MAIN, RATE, 4), (PHONES, 44100, 4), (OTHER, RATE, 2)]).with_inputs(&[("Mic", RATE, 1)])
}

struct Rig {
    sink: Arc<NullSinkFactory>,
    h: EngineHandle,
    dir: tempfile::TempDir,
    wav: String,
}

fn rig_on(factory: NullSinkFactory, settings: EngineSettings) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("dc.wav");
    write_wav(&wav);
    let sink = Arc::new(factory);
    let h = Engine::start(sink.clone() as Arc<dyn SinkFactory>, settings).unwrap();
    Rig { sink, h, wav: wav.to_string_lossy().into_owned(), dir }
}

fn rig() -> Rig {
    rig_on(factory(), EngineSettings::default())
}

impl Rig {
    /// Pumps every device until the last frame of `device`'s block satisfies `cond` (3 s).
    fn until(&self, what: &str, device: &str, cond: impl Fn(&[f32]) -> bool) {
        let end = Instant::now() + Duration::from_secs(3);
        let mut last = Vec::new();
        loop {
            for d in [MAIN, PHONES, OTHER] {
                let b = self.sink.pump(d, BLOCK);
                if d == device && !b.is_empty() {
                    last = b[b.len() - b.len() / BLOCK..].to_vec();
                }
            }
            if !last.is_empty() && cond(&last) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for: {what}; last frame {last:?}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn play(&self, device: Option<&str>) {
        self.h.play(PlayRequest { path: self.wav.clone(), device_name: device.map(String::from), volume: 1.0, looping: true, to_program: true, program_gain: 1.0, ..Default::default() });
    }
}

/// Exactly these channels carry sound.
fn on(channels: &[usize]) -> impl Fn(&[f32]) -> bool + '_ {
    move |f| f.iter().enumerate().all(|(i, s)| (s.abs() > 0.1) == channels.contains(&i))
}

fn route(device: &str, a: u32, b: u32) -> Option<CueRoute> {
    Some(CueRoute { device: device.into(), channels: Some(vec![a, b]) })
}

#[test]
fn main_pair_moves_playing_voices_and_monitored_inputs() {
    let r = rig();
    r.h.select_device(Some(MAIN.into()));
    r.play(None);
    r.until("first channels by default (mono on both)", MAIN, on(&[0, 1]));
    r.h.set_outputs(Some([2, 3]), None);
    r.until("the playing voice moves", MAIN, on(&[2, 3]));
    r.h.stop_all();
    r.play(None);
    r.until("new plays use the pair", MAIN, on(&[2, 3]));
    r.h.stop_all();
    r.h.set_input(InputConfig { id: 1, device_name: "Mic".into(), channels: (0, None), volume: 1.0, mute: false, to_program: false, monitor: true, talkover: false });
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        r.sink.pump_input("Mic", &[V; BLOCK]);
        let b = r.sink.pump(MAIN, BLOCK);
        if !b.is_empty() && on(&[2, 3])(&b[b.len() - 4..]) {
            break;
        }
        assert!(Instant::now() < end, "monitored input on the main pair");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_device_named_as_main_shares_its_stream() {
    let r = rig();
    // Main is the system default; naming the default device must not open a second stream.
    r.h.select_device(None);
    r.play(None);
    r.until("main plays", MAIN, on(&[0, 1]));
    r.h.play(PlayRequest { path: r.wav.clone(), device_name: Some(MAIN.into()), output_channels: Some(vec![2, 3]), volume: 1.0, looping: true, ..Default::default() });
    r.until("both in one stream", MAIN, on(&[0, 1, 2, 3]));
}

#[test]
fn booth_copies_the_main_pair_on_the_same_and_on_another_device_without_touching_program() {
    let r = rig();
    r.h.select_device(Some(MAIN.into()));
    r.play(None);
    r.until("main plays", MAIN, on(&[0, 1]));
    let mut tap = loop {
        if let Some((tap, _)) = r.h.program_tap() {
            break tap;
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    let mut program = || {
        while tap.pop().is_ok() {}
        r.sink.pump(MAIN, BLOCK);
        let mut last = 0.0;
        while let Ok(s) = tap.pop() {
            last = s;
        }
        last
    };
    let air = program();
    assert!(air > 0.1);

    r.h.set_outputs(None, route(MAIN, 2, 3));
    r.until("booth on the same device", MAIN, |f| on(&[0, 1, 2, 3])(f) && (f[2] - f[0]).abs() < 1e-6);
    assert!((program() - air).abs() < 1e-6, "program unchanged");

    r.h.set_outputs(None, route(PHONES, 2, 3));
    // Another device on another clock (44.1 kHz): through the drift ring, at the same level.
    let level = r.sink.pump(MAIN, BLOCK)[2 * 4];
    r.until("booth on another device", PHONES, |f| on(&[2, 3])(f) && (f[2] - level).abs() < 1e-3);
    r.until("and off the main device's other pair", MAIN, on(&[0, 1]));
    assert!((program() - air).abs() < 1e-6, "program unchanged");

    r.h.set_outputs(None, None);
    r.until("booth off", PHONES, on(&[]));
    // The main pair itself would only double the main output.
    r.h.set_outputs(None, route(MAIN, 0, 1));
    std::thread::sleep(Duration::from_millis(50));
    r.until("not doubled", MAIN, |f| on(&[0, 1])(f) && (f[0] - level).abs() < 1e-3);
}

#[test]
fn sample_rate_is_used_where_supported_else_the_device_default() {
    let r = rig_on(factory().with_rate(MAIN, 96000), EngineSettings { sample_rate: Some(96000), ..Default::default() });
    let ev = r.h.events();
    let rate = || loop {
        if let EngineEvent::OutputRate(r) = ev.recv_timeout(Duration::from_secs(3)).unwrap() {
            return r;
        }
    };
    r.h.select_device(Some(MAIN.into()));
    assert_eq!(rate(), 96000);
    r.h.select_device(Some(PHONES.into()));
    assert_eq!(rate(), 44100, "unsupported: the device default");
    drop(r.dir);
}

#[test]
fn a_busy_driver_is_reported_and_never_replaced_by_another_device() {
    let r = rig_on(factory().with_busy(OTHER), EngineSettings::default());
    let ev = r.h.events();
    r.h.select_device(Some(MAIN.into()));
    r.h.play(PlayRequest { path: r.wav.clone(), device_name: Some(OTHER.into()), volume: 1.0, ..Default::default() });
    let (mut notice, mut failed) = (None, false);
    while notice.is_none() || !failed {
        match ev.recv_timeout(Duration::from_secs(5)).expect("notice and PlayFailed") {
            EngineEvent::Notice(m) => notice = Some(m),
            EngineEvent::PlayFailed { reason, .. } => failed = reason.contains("in use"),
            EngineEvent::VoiceStarted { .. } => panic!("played somewhere else"),
            _ => {}
        }
    }
    assert!(notice.unwrap().contains(OTHER));

    // A sound meant for air still gets there, without being heard on another output.
    let mut tap = loop {
        if let Some((tap, _)) = r.h.program_tap() {
            break tap;
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    r.play(Some(OTHER));
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(r.sink.pump(MAIN, BLOCK).iter().all(|s| *s == 0.0), "silent on main");
        if std::iter::from_fn(|| tap.pop().ok()).any(|s| s > 0.1) {
            break;
        }
        assert!(Instant::now() < end, "on air");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn controller(r: &Rig, settings: &[(&str, &str)]) -> (Controller, Arc<RecordingEmitter>) {
    let (storage, _) = Storage::open(&r.dir.path().join("db")).unwrap();
    for (k, v) in settings {
        storage.set_setting(k, v).unwrap();
    }
    let em = Arc::new(RecordingEmitter::default());
    let ctl = Controller::new(storage, r.h.clone(), r.h.events(), em.clone() as Arc<dyn Emitter>, Arc::new(ManualClock::default()) as Arc<dyn Clock>).unwrap();
    (ctl, em)
}

#[test]
fn deck_and_headphone_choices_route_and_persist() {
    let r = rig();
    let (mut c, _) = controller(&r, &[]);
    r.h.select_device(Some(MAIN.into()));
    c.set_setting("deck1Device", PHONES).unwrap();
    c.set_setting("deck1Channels", "2,3").unwrap();
    c.set_setting("sampleRate", "44100").unwrap();
    assert_eq!(c.set_setting("sampleRate", "12345"), Err(CtlError::InvalidValue));
    assert_eq!(c.set_setting("boothChannels", "x"), Err(CtlError::InvalidValue));
    assert_eq!(c.set_setting("deck9Device", PHONES), Err(CtlError::UnknownSetting("deck9Device".into())));
    c.deck_crossfader(0.0).unwrap();
    c.deck_load(0, &r.wav).unwrap();
    c.deck_play(0).unwrap();
    r.until("deck on its own device and pair", PHONES, on(&[2, 3]));
    r.until("and not on main", MAIN, on(&[]));

    // Headphones chosen while the deck plays and is cued: the copy goes there as set from the UI.
    c.set_setting("cueDevice", MAIN).unwrap();
    c.set_setting("cueChannels", "2,3").unwrap();
    c.deck_routing(0, true, true).unwrap();
    r.until("headphones on main's second pair", MAIN, on(&[2, 3]));

    let s = c.state_snapshot().settings;
    assert_eq!((s.sample_rate, s.deck_outputs.len()), (Some(44100), 4));
    assert_eq!((s.deck_outputs[0].device.as_deref(), s.deck_outputs[0].channels), (Some(PHONES), Some([2, 3])));
    drop(c);
    let (c, _) = controller(&r, &[]);
    assert_eq!(c.state_snapshot().settings, s, "persisted");
}

#[test]
fn a_host_change_forgets_every_output_and_a_device_change_the_main_pair() {
    let r = rig();
    let (mut c, _) = controller(&r, &[("mainChannels", "2,3"), ("boothDevice", PHONES), ("deck2Device", PHONES), ("cueDevice", PHONES)]);
    assert_eq!(c.state_snapshot().settings.main_channels, Some([2, 3]));
    c.set_setting("audioHost", "NoSuchHost").unwrap();
    let s = c.state_snapshot();
    assert_eq!((s.settings.main_channels, s.settings.booth.device, s.broadcast.cue_device), (None, None, None));
    assert!(s.settings.deck_outputs.iter().all(|o| o.device.is_none()));
}
