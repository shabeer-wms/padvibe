use padvibe_lib::audio::engine::{CueRoute, Engine, EngineEvent, EngineHandle, EngineSettings, PlayRequest, STOPPED_BEFORE_START};
use padvibe_lib::audio::program::InputConfig;
use padvibe_lib::audio::sink::{NullSinkFactory, SinkFactory};
use padvibe_lib::model::FilterType;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;

// Counts allocations and frees made by the current thread while armed.
struct Counting;
thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
    static FREES: Cell<usize> = const { Cell::new(0) };
}
fn count(c: &'static std::thread::LocalKey<Cell<usize>>) {
    let _ = ARMED.try_with(|a| {
        if a.get() {
            let _ = c.try_with(|n| n.set(n.get() + 1));
        }
    });
}
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        count(&ALLOCS);
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        count(&FREES);
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        count(&ALLOCS);
        System.realloc(p, l, n)
    }
}
#[global_allocator]
static A: Counting = Counting;

const DEV: &str = "Null Output";
const RATE: usize = 48000;
const TIMEOUT: Duration = Duration::from_secs(2);

struct Rig {
    sink: Arc<NullSinkFactory>,
    h: EngineHandle,
    ev: Receiver<EngineEvent>,
    dir: tempfile::TempDir,
    /// `VoiceStarted` seen before `started` asked for it.
    early: std::sync::Mutex<HashSet<u64>>,
}

fn rig() -> Rig {
    rig_on(NullSinkFactory::default())
}

fn rig_on(sink: NullSinkFactory) -> Rig {
    let sink = Arc::new(sink);
    let h = Engine::start(sink.clone() as Arc<dyn SinkFactory>, EngineSettings::default()).unwrap();
    let ev = h.events();
    Rig { sink, h, ev, dir: tempfile::tempdir().unwrap(), early: Default::default() }
}

impl Rig {
    /// Mono f32 48 kHz wav of constant `value`.
    fn wav(&self, name: &str, frames: usize, value: f32) -> String {
        self.wav_at(name, RATE as u32, frames, value)
    }

    fn wav_at(&self, name: &str, rate: u32, frames: usize, value: f32) -> String {
        let path = self.dir.path().join(name);
        write_wav_at(&path, rate, frames, value);
        path.to_string_lossy().into_owned()
    }

    fn pump(&self, frames: usize) -> Vec<f32> {
        self.sink.pump(DEV, frames)
    }

    /// Pumps `frames` in 256-frame blocks; returns the last block.
    fn pump_blocks(&self, mut frames: usize) -> Vec<f32> {
        let mut last = Vec::new();
        while frames > 0 {
            let n = frames.min(256);
            last = self.pump(n);
            frames -= n;
        }
        last
    }

    /// Next event within 2 s, calling `between` while waiting (`Decoding` is skipped: see `raw`).
    fn next_with(&self, mut between: impl FnMut()) -> EngineEvent {
        loop {
            match self.raw(&mut between) {
                EngineEvent::Decoding { .. } | EngineEvent::Decoded { .. } | EngineEvent::OutputRate(_) => {}
                e => return e,
            }
        }
    }

    /// Next event of any kind within 2 s.
    fn raw(&self, mut between: impl FnMut()) -> EngineEvent {
        let end = Instant::now() + TIMEOUT;
        while Instant::now() < end {
            between();
            if let Ok(e) = self.ev.recv_timeout(Duration::from_millis(1)) {
                return e;
            }
        }
        panic!("no engine event within 2 s");
    }

    /// The play `id` reports it waits for its decode.
    fn decoding(&self, id: u64) {
        match self.raw(|| {}) {
            EngineEvent::Decoding { voice, .. } if voice == id => {}
            e => panic!("expected Decoding({id}), got {e:?}"),
        }
    }

    fn next(&self) -> EngineEvent {
        self.next_with(|| {})
    }

    /// Next event while running the callback on empty blocks (adopts queued voices, plays nothing).
    fn next_adopting(&self) -> EngineEvent {
        self.next_with(|| {
            self.pump(0);
        })
    }

    /// `VoiceStarted` fires once the device callback has adopted the voice. Different uncached
    /// files decode in parallel, so their starts may come in any order: others seen first are kept.
    fn started(&self, id: u64) {
        if self.early.lock().unwrap().remove(&id) {
            return;
        }
        loop {
            match self.next_adopting() {
                EngineEvent::VoiceStarted { voice, .. } if voice == id => return,
                EngineEvent::VoiceStarted { voice, .. } => {
                    self.early.lock().unwrap().insert(voice);
                }
                e => panic!("expected VoiceStarted({id}), got {e:?}"),
            }
        }
    }

    fn finished(&self) -> u64 {
        match self.next() {
            EngineEvent::VoiceFinished { voice, .. } => voice,
            e => panic!("expected VoiceFinished, got {e:?}"),
        }
    }

    /// Proves the engine thread has run a full loop (commands and voice servicing) since this
    /// call: two plays of a missing file; returns every other event seen before the second failure.
    fn barrier(&self) -> Vec<EngineEvent> {
        let missing = self.dir.path().join("barrier-missing.wav").to_string_lossy().into_owned();
        self.h.play(req(&missing));
        self.h.play(req(&missing));
        let (mut fails, mut other) = (0, Vec::new());
        let end = Instant::now() + TIMEOUT;
        while fails < 2 {
            assert!(Instant::now() < end, "barrier not reached within 2 s");
            match self.next() {
                EngineEvent::PlayFailed { path, .. } if path == missing => fails += 1,
                e => other.push(e),
            }
        }
        other
    }

    /// `VoiceStarted(id)` with no `Decoding` before it (the audio was ready).
    fn started_now(&self, id: u64) {
        let mut e = self.raw(|| {
            self.pump(0);
        });
        while matches!(e, EngineEvent::OutputRate(_)) {
            e = self.raw(|| {
                self.pump(0);
            });
        }
        match e {
            EngineEvent::VoiceStarted { voice, .. } if voice == id => {}
            e => panic!("expected VoiceStarted({id}) at once, got {e:?}"),
        }
    }

    /// Pumps until a voice finishes; returns it.
    fn finished_after_pumping(&self) -> u64 {
        match self.next_with(|| {
            self.pump(256);
        }) {
            EngineEvent::VoiceFinished { voice, .. } => voice,
            e => panic!("expected VoiceFinished, got {e:?}"),
        }
    }

    /// Polls `ok` for up to 5 s.
    fn wait_snapshot_long(&self, ok: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !ok() {
            assert!(Instant::now() < end, "condition not met within 5 s");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Polls the snapshot (no pumping) until `ok` holds.
    fn wait_snapshot(&self, ok: impl Fn(&padvibe_lib::audio::engine::EngineSnapshot) -> bool) {
        let end = Instant::now() + TIMEOUT;
        while !ok(&self.h.snapshot()) {
            assert!(Instant::now() < end, "snapshot condition not met within 2 s");
            std::thread::yield_now();
        }
    }
}

/// Asserts a natural end: `VoiceFinished` with `ended` and the cursor at the duration.
fn assert_ended(e: EngineEvent, id: u64, path: &str, duration_s: f64) {
    match e {
        EngineEvent::VoiceFinished { voice, path: p, position_s, ended } => {
            assert_eq!((voice, p.as_str(), ended), (id, path, true));
            assert!((position_s - duration_s).abs() < 1e-9, "position {position_s}");
        }
        e => panic!("expected VoiceFinished, got {e:?}"),
    }
}

fn write_wav(path: &Path, frames: usize, value: f32) {
    write_wav_at(path, RATE as u32, frames, value)
}

fn write_wav_at(path: &Path, rate: u32, frames: usize, value: f32) {
    let spec = hound::WavSpec { channels: 1, sample_rate: rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..frames {
        w.write_sample(value).unwrap();
    }
    w.finalize().unwrap();
}

fn req(path: &str) -> PlayRequest {
    PlayRequest {
        path: path.to_string(),
        device_name: None,
        volume: 1.0,
        looping: false,
        output_channels: None,
        filter_type: FilterType::None,
        filter_hz: 20000.0,
        start_seconds: 0.0,
        ..Default::default()
    }
}

fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-5, "{a} != {b}");
}

/// Last stereo frame of a block.
fn last(block: &[f32]) -> (f32, f32) {
    (block[block.len() - 2], block[block.len() - 1])
}

#[test]
fn play_emits_started_then_finished() {
    let r = rig();
    let p = r.wav("a.wav", 4800, 0.5);
    let id = r.h.play(req(&p));
    match r.next_adopting() {
        EngineEvent::VoiceStarted { voice, path, duration_s } => {
            assert_eq!((voice, path.as_str()), (id, p.as_str()));
            assert!((duration_s - 0.1).abs() < 1e-9, "{duration_s}");
        }
        e => panic!("{e:?}"),
    }
    let mut heard = false;
    let e = r.next_with(|| heard |= r.pump(256).iter().any(|s| *s != 0.0));
    assert_ended(e, id, &p, 0.1);
    assert!(heard);
    assert!(r.h.snapshot().voices.is_empty());
    // VoiceFinished fires once.
    r.pump_blocks(4096);
    assert!(r.barrier().is_empty());
}

#[test]
fn stop_path_stops_all_voices_for_that_path() {
    let r = rig();
    let a = r.wav("a.wav", RATE, 0.3);
    let b = r.wav("b.wav", RATE, 0.1);
    let (a1, a2, b1) = (r.h.play(req(&a)), r.h.play(req(&a)), r.h.play(req(&b)));
    for id in [a1, a2, b1] {
        r.started(id);
    }
    r.h.stop_path(&a);
    let stopped: HashSet<u64> = [r.finished(), r.finished()].into();
    assert_eq!(stopped, [a1, a2].into());
    let snap = r.h.snapshot();
    assert_eq!(snap.voices.len(), 1);
    assert_eq!((snap.voices[0].voice, snap.voices[0].path.as_str()), (b1, b.as_str()));
    let (l, rr) = last(&r.pump(1024));
    close(l, 0.1f32.tanh());
    close(rr, 0.1f32.tanh());
}

#[test]
fn two_pads_same_path_share_stop() {
    let r = rig();
    let p = r.wav("shared.wav", RATE, 0.2);
    let (v1, v2) = (r.h.play(req(&p)), r.h.play(req(&p)));
    r.started(v1);
    r.started(v2);
    close(last(&r.pump(1024)).0, 0.4f32.tanh());
    r.h.stop_path(&p);
    let stopped: HashSet<u64> = [r.finished(), r.finished()].into();
    assert_eq!(stopped, [v1, v2].into());
    assert!(r.h.snapshot().voices.is_empty());
    assert!(r.pump(256).iter().all(|s| *s == 0.0));
}

#[test]
fn pause_position_is_cursor_based() {
    let r = rig();
    let p = r.wav("long.wav", RATE * 2, 0.2);
    let id = r.h.play(req(&p));
    r.started(id);
    r.pump_blocks(RATE / 2);
    let snap = r.h.snapshot();
    assert_eq!(snap.voices.len(), 1);
    let v = &snap.voices[0];
    assert!((v.position_s - 0.5).abs() <= 256.0 / RATE as f64, "position {}", v.position_s);
    assert!((v.duration_s - 2.0).abs() < 1e-9);
    // Wall-clock time does not move the cursor.
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(r.h.snapshot().voices[0].position_s, v.position_s);
}

#[test]
fn seek_sets_cursor_and_clears_finished() {
    let r = rig();
    r.h.pause_reaper(true);
    let p = r.wav("short.wav", 4800, 0.5);
    let id = r.h.play(req(&p));
    r.started(id);
    r.pump_blocks(9600);
    let v = r.h.snapshot().voices[0].clone();
    assert!((v.position_s - 0.1).abs() < 1e-9, "finished voice sits at its end: {}", v.position_s);
    let one = 1.0 / RATE as f64;
    let seek_to = |secs: f64, want: f64| {
        r.h.seek_path(&p, secs);
        let end = Instant::now() + TIMEOUT;
        loop {
            r.pump(1);
            let pos = r.h.snapshot().voices[0].position_s;
            if pos >= want && pos <= want + 2.0 * one {
                break;
            }
            assert!(Instant::now() < end, "seek to {secs} not applied: {pos}");
        }
    };
    seek_to(0.05, 0.05);
    assert!(r.pump(256).iter().all(|s| (s - 0.5f32.tanh()).abs() < 1e-6), "voice plays again after seek");
    seek_to(-5.0, 0.0);
    seek_to(f64::NAN, 0.0);
    r.h.pause_reaper(false);
    // Playing again: not reaped while it runs, then finishes normally.
    assert!(r.barrier().is_empty());
    assert_ended(r.next_with(|| drop(r.pump(256))), id, &p, 0.1);
    // Seek past the end clamps to the duration (on a fresh voice, reaper paused again).
    r.h.pause_reaper(true);
    let id = r.h.play(req(&p));
    r.started(id);
    r.h.seek_path(&p, 99.0);
    let end = Instant::now() + TIMEOUT;
    while r.h.snapshot().voices[0].position_s < 0.1 {
        r.pump(1);
        assert!(Instant::now() < end);
    }
    assert!((r.h.snapshot().voices[0].position_s - 0.1).abs() < 1e-9);
}

#[test]
fn loop_toggle_applies_live() {
    let r = rig();
    let p = r.wav("loop.wav", 4800, 0.5);
    let id = r.h.play(req(&p));
    r.started(id);
    r.h.set_looping(&p, true);
    r.wait_snapshot(|s| s.voices[0].looping);
    r.pump_blocks(RATE * 3 / 10);
    assert!(r.barrier().is_empty(), "a looping voice does not finish");
    let v = r.h.snapshot().voices[0].clone();
    assert!(v.looping && v.position_s <= 0.1, "{v:?}");
    r.h.set_looping(&p, false);
    r.wait_snapshot(|s| !s.voices[0].looping);
    // Deterministic in audio time: the callback goes silent within one loop length plus a block.
    let mut pumped = 0;
    while r.pump(256).iter().any(|s| *s != 0.0) {
        pumped += 256;
        assert!(pumped <= 4800 + 256, "still playing {pumped} frames after loop off");
    }
    assert_ended(r.next(), id, &p, 0.1);
}

#[test]
fn callback_never_removes_voices() {
    let r = rig();
    r.h.pause_reaper(true);
    let p = r.wav("blip.wav", 2400, 0.5);
    let id = r.h.play(req(&p));
    r.started(id);
    r.pump_blocks(4800);
    for _ in 0..20 {
        r.pump(256);
    }
    // Finished inside the callback, but still listed: only the engine thread reaps.
    assert!(r.barrier().is_empty());
    let snap = r.h.snapshot();
    assert_eq!(snap.voices.len(), 1);
    assert_eq!(snap.voices[0].voice, id);
    assert!((snap.voices[0].position_s - 0.05).abs() < 1e-9);
    r.h.pause_reaper(false);
    assert_ended(r.next(), id, &p, 0.05);
    assert!(r.h.snapshot().voices.is_empty());
}

#[test]
fn ten_voices_same_block_mix_without_overflow() {
    let r = rig();
    let quiet = r.wav("quiet.wav", RATE, 0.05);
    let ids: Vec<u64> = (0..10).map(|_| r.h.play(req(&quiet))).collect();
    for id in &ids {
        r.started(*id);
    }
    assert_eq!(r.h.snapshot().voices.len(), 10);
    let (l, rr) = last(&r.pump(1024));
    close(l, 0.5f32.tanh());
    close(rr, 0.5f32.tanh());
    let loud = r.wav("loud.wav", RATE, 0.9);
    let ids: Vec<u64> = (0..10).map(|_| r.h.play(req(&loud))).collect();
    for id in &ids {
        r.started(*id);
    }
    let out = r.pump(2048);
    assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    let lv = r.h.snapshot().levels;
    assert!(lv.peak_l > 0.99 && lv.peak_l <= 1.0, "{lv:?}");
}

#[test]
fn corrupt_file_emits_play_failed_and_engine_keeps_working() {
    let r = rig();
    let corrupt = r.dir.path().join("corrupt.wav");
    std::fs::write(&corrupt, b"RIFF\x10\x00\x00\x00WAVEnot really audio at all").unwrap();
    let empty = r.dir.path().join("empty.mp3");
    std::fs::write(&empty, b"").unwrap();
    let unsupported = r.dir.path().join("notes.txt");
    std::fs::write(&unsupported, b"hello").unwrap();
    for bad in [&corrupt, &empty, &unsupported] {
        let bad = bad.to_string_lossy().into_owned();
        r.h.play(req(&bad));
        match r.next() {
            EngineEvent::PlayFailed { path, reason } => {
                assert_eq!(path, bad);
                assert!(!reason.is_empty() && reason.len() < 60, "{reason}");
            }
            e => panic!("{e:?}"),
        }
    }
    let good = r.wav("good.wav", RATE, 0.3);
    let id = r.h.play(req(&good));
    r.started(id);
    close(last(&r.pump(1024)).0, 0.3f32.tanh());
}

#[test]
fn missing_file_emits_play_failed() {
    let r = rig();
    let missing = r.dir.path().join("gone.wav").to_string_lossy().into_owned();
    r.h.play(req(&missing));
    assert_eq!(r.next(), EngineEvent::PlayFailed { path: missing, reason: "file not found".into() });
    let good = r.wav("good.wav", RATE, 0.3);
    let id = r.h.play(req(&good));
    r.started(id);
}

#[test]
fn master_volume_scales_output() {
    let r = rig();
    let p = r.wav("half.wav", RATE * 2, 0.5);
    r.h.set_master_volume(0.5);
    let id = r.h.play(req(&p));
    r.started(id);
    close(last(&r.pump(1024)).0, 0.25f32.tanh());
    r.h.set_master_volume(1.0);
    close(last(&r.pump_blocks(RATE / 4)).0, 0.5f32.tanh()); // the master glides (10 ms), so let it settle
    r.h.set_master_volume(3.0); // clamped to 1
    close(last(&r.pump(256)).0, 0.5f32.tanh());
    r.h.set_master_volume(f32::NAN); // ignored
    close(last(&r.pump(256)).0, 0.5f32.tanh());
    // Per-voice volume applies live too.
    r.h.set_volume(&p, 0.2);
    assert!(r.barrier().is_empty()); // the engine has forwarded it to the callback
    close(last(&r.pump_blocks(RATE / 4)).0, 0.1f32.tanh());
}

/// Per-sample gain of the left channel of a constant-0.5 voice (tanh undone).
fn left_gains(block: &[f32]) -> Vec<f32> {
    block.chunks(2).map(|f| f[0].atanh() / 0.5).collect()
}

#[test]
fn set_volume_and_master_take_effect_smoothly() {
    let r = rig();
    let p = r.wav("dc.wav", RATE * 4, 0.5);
    let id = r.h.play(req(&p));
    r.started(id);
    r.pump_blocks(RATE / 10); // fade-in done, gain settled at 1
    let limit = 1.5 / (0.010 * RATE as f32);
    let ramp = |from: f32, to: f32, g: &[f32]| {
        let (mut prev, mut step) = (from, 0.0f32);
        for &x in g {
            step = step.max((x - prev).abs());
            assert!((x - from) * (to - from) >= -1e-6, "stays between {from} and {to}");
            prev = x;
        }
        assert!(step < limit, "largest step {step}");
        assert!((g[0] - from).abs() > 0.0 && (g[0] - from).abs() < 0.01, "ramp starts at once: {}", g[0]);
    };
    r.h.set_volume(&p, 0.0);
    assert!(r.barrier().is_empty());
    let g = left_gains(&r.pump(RATE / 5)); // one 200 ms block
    ramp(1.0, 0.0, &g);
    assert!(g.windows(2).all(|w| w[1] <= w[0] + 1e-6));
    assert_eq!(*g.last().unwrap(), 0.0);
    r.h.set_volume(&p, 1.0);
    assert!(r.barrier().is_empty());
    let g = left_gains(&r.pump(RATE / 5));
    ramp(0.0, 1.0, &g);
    assert!(g.windows(2).all(|w| w[1] >= w[0] - 1e-6));
    r.h.set_master_volume(0.0);
    let g = left_gains(&r.pump(RATE / 5));
    ramp(1.0, 0.0, &g);
    assert_eq!(*g.last().unwrap(), 0.0);
}

#[test]
fn unload_stops_and_evicts() {
    let r = rig();
    let p = r.wav("swap.wav", RATE, 0.5);
    let v1 = r.h.play(req(&p));
    r.started(v1);
    close(last(&r.pump(1024)).0, 0.5f32.tanh());
    // Same size, same mtime, new content: the cache cannot tell it changed.
    let mtime = std::fs::metadata(&p).unwrap().modified().unwrap();
    write_wav(Path::new(&p), RATE, 0.2);
    std::fs::File::options().write(true).open(&p).unwrap().set_modified(mtime).unwrap();
    r.h.stop_path(&p);
    assert_eq!(r.finished(), v1);
    let v2 = r.h.play(req(&p));
    r.started(v2);
    close(last(&r.pump(1024)).0, 0.5f32.tanh()); // still the cached decode
    r.h.unload(&p);
    assert_eq!(r.finished(), v2);
    assert!(r.h.snapshot().voices.is_empty());
    let v3 = r.h.play(req(&p));
    r.started(v3);
    close(last(&r.pump(1024)).0, 0.2f32.tanh()); // decoded afresh
}

#[test]
fn device_open_failure_is_retried() {
    // Recovery beyond one retry (host rebuild, default fallback) is covered in tests/devices.rs.
    let r = rig();
    let p = r.wav("a.wav", RATE, 0.3);
    r.sink.fail_next_open();
    let id = r.h.play(req(&p));
    r.started(id);
}

#[test]
fn render_callback_never_allocates_or_frees() {
    // The main device renders Program (a send, a talkover input, a remote device's ring); "Other"
    // sends its Program sends through a drift ring; "Mic" is a live input.
    let r = rig_on(NullSinkFactory::new(&[(DEV, 48000, 2), ("Other", 48000, 2)]).with_inputs(&[("Mic", 48000, 2)]));
    let long = r.wav("long.wav", RATE, 0.1);
    let blip = r.wav("blip.wav", 100, 0.1);
    let mic = InputConfig { id: 1, device_name: "Mic".into(), channels: (0, Some(1)), volume: 1.0, mute: false, to_program: true, monitor: true, talkover: true };
    r.h.set_input(mic);
    match r.next_adopting() {
        EngineEvent::InputStatus { id: 1, ok: true } => {}
        e => panic!("expected the input open, got {e:?}"),
    }
    let o = r.wav("other.wav", RATE, 0.1);
    let other = r.h.play(PlayRequest { device_name: Some("Other".into()), to_program: true, program_gain: 1.0, ..req(&o) });
    match r.next_with(|| {
        r.sink.pump("Other", 0);
    }) {
        EngineEvent::VoiceStarted { voice, .. } if voice == other => {}
        e => panic!("expected VoiceStarted on Other, got {e:?}"),
    }
    // Open the device and lock the null sink's own mutex once: std may allocate on a mutex's first
    // lock, and that belongs to the test double, not to the callback.
    let w = r.h.play(PlayRequest { to_program: true, program_gain: 0.5, ..req(&long) });
    r.started(w); // runs the callback, which adopts each voice before it counts as started
    let mic_block = [0.2f32; 512 * 2];
    r.sink.pump_input("Mic", &mic_block);
    let (a, b, c) = (r.h.play(req(&long)), r.h.play(req(&long)), r.h.play(req(&blip)));
    for id in [a, b, c] {
        r.started(id);
    }
    r.h.stop_path(&long); // three Removes
    let stopped: HashSet<u64> = [r.finished(), r.finished(), r.finished()].into();
    assert_eq!(stopped, [w, a, b].into());
    // A trimmed region with fades, and a commanded fade-out applied in the measured pump.
    let d = r.h.play(PlayRequest { start_seconds: 0.1, end_seconds: Some(0.9), fade_in_ms: 50, fade_out_ms: 50, ..req(&long) });
    r.started(d);
    r.h.fade_out_path(&long, 200);
    r.h.set_looping(&long, true);
    r.h.set_volume(&long, 0.5);
    r.h.set_filter(&long, FilterType::LowPass, 2000.0);
    r.h.seek_path(&long, 0.25);
    r.h.set_program_send(&long, true, 0.7);
    // A live re-route, the booth tap and its feed on the other device.
    r.h.set_outputs(Some([1, 0]), Some(CueRoute { device: "Other".into(), channels: Some(vec![0, 1]) }));
    r.h.stop_path(&o); // a hand-back from the other device too
    assert!(matches!(r.barrier()[..], [EngineEvent::VoiceFinished { voice, .. }] if voice == other)); // every command above is queued
    // One pump per callback applies Remove x3, loop, volume, filter, seek and send, and ends the blip.
    ALLOCS.with(|n| n.set(0));
    FREES.with(|n| n.set(0));
    ARMED.with(|x| x.set(true));
    r.sink.pump_input("Mic", &mic_block);
    let captured = ALLOCS.with(|n| n.get());
    let other_out = r.sink.pump("Other", 512); // kept: dropping it here would count
    let out = r.pump(512);
    ARMED.with(|x| x.set(false));
    assert_eq!(captured, 0, "the input callback must not allocate");
    assert_eq!(ALLOCS.with(|n| n.get()), 2, "only the two buffer pump returns may allocate");
    assert_eq!(FREES.with(|n| n.get()), 0, "the callbacks must not free (or drop voices)");
    assert!(out.iter().any(|s| *s != 0.0));
    drop(other_out);
    // The blip's finish and the stopped voices are handled on the engine thread afterwards.
    assert_eq!(r.finished(), c);
}

#[test]
fn trigger_stop_storm_1000_cycles_does_not_deadlock() {
    let r = rig();
    let p = r.wav("storm.wav", RATE, 0.1);
    let stop = AtomicBool::new(false);
    let start = Instant::now();
    std::thread::scope(|s| {
        s.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                r.pump(256);
                std::thread::yield_now();
            }
        });
        // Stops the pumper even when an assertion below panics (else the scope never ends).
        struct StopOnDrop<'a>(&'a AtomicBool);
        impl Drop for StopOnDrop<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let _stop = StopOnDrop(&stop);
        for _ in 0..1000 {
            r.h.play(req(&p));
            r.h.stop_path(&p);
        }
        let last_id = r.h.play(req(&p));
        let (mut started, mut finished, mut failed) = (HashSet::new(), HashSet::new(), 0usize);
        // The last play settles as started or as failed (all voice slots may still be in transit).
        let mut last_settled = false;
        let end = Instant::now() + TIMEOUT;
        while !last_settled {
            assert!(Instant::now() < end, "storm events did not settle within 2 s");
            match r.next() {
                EngineEvent::VoiceStarted { voice, .. } => {
                    assert!(started.insert(voice));
                    last_settled |= voice == last_id;
                }
                EngineEvent::VoiceFinished { voice, .. } => assert!(finished.insert(voice), "finished twice: {voice}"),
                EngineEvent::PlayFailed { reason, .. } => {
                    // Stopped before the callback adopted it, or all slots in transit.
                    assert!(reason == STOPPED_BEFORE_START || reason == "too many sounds playing", "{reason}");
                    failed += 1;
                    last_settled = started.len() + failed == 1001;
                }
                e => panic!("{e:?}"),
            }
        }
        r.h.stop_all();
        let end = Instant::now() + TIMEOUT;
        while finished.len() < started.len() {
            assert!(Instant::now() < end, "stop_all did not finish every voice within 2 s");
            match r.next() {
                EngineEvent::VoiceFinished { voice, .. } => assert!(finished.insert(voice), "finished twice: {voice}"),
                e => panic!("{e:?}"),
            }
        }
        assert_eq!(started, finished);
        assert_eq!(started.len() + failed, 1001);
        assert!(r.h.snapshot().voices.is_empty());
        // Capacity comes back once the callback hands the stopped voices back.
        let end = Instant::now() + TIMEOUT;
        loop {
            assert!(Instant::now() < end, "voice capacity did not come back within 2 s");
            let id = r.h.play(req(&p));
            match r.next() {
                EngineEvent::VoiceStarted { voice, .. } if voice == id => break,
                EngineEvent::PlayFailed { reason, .. } if reason == "too many sounds playing" => continue,
                e => panic!("{e:?}"),
            }
        }
    });
    assert!(start.elapsed() < TIMEOUT, "storm took {:?}", start.elapsed());
}

#[test]
fn stop_reports_the_final_cursor_and_not_ended() {
    let r = rig();
    let p = r.wav("long.wav", RATE * 2, 0.2);
    let id = r.h.play(req(&p));
    r.started(id);
    r.pump_blocks(RATE / 2);
    r.h.stop_path(&p);
    match r.next() {
        EngineEvent::VoiceFinished { voice, path, position_s, ended } => {
            assert_eq!((voice, path.as_str(), ended), (id, p.as_str(), false));
            assert!((position_s - 0.5).abs() <= 256.0 / RATE as f64, "position {position_s}");
        }
        e => panic!("{e:?}"),
    }
}

#[test]
fn start_seconds_starts_mid_file_and_clamps() {
    let r = rig();
    r.h.pause_reaper(true); // the voice started past the end ends at once; keep it listed
    let p = r.wav("long.wav", RATE * 2, 0.2);
    let play_at = |secs: f64| {
        let mut q = req(&p);
        q.start_seconds = secs;
        let id = r.h.play(q);
        r.started(id);
        r.pump(256);
        let pos = r.h.snapshot().voices.iter().find(|v| v.voice == id).unwrap().position_s;
        r.h.stop_path(&p);
        r.finished();
        pos
    };
    let block = 256.0 / RATE as f64;
    assert!((play_at(0.5) - (0.5 + block)).abs() < 1e-9);
    assert!((play_at(-3.0) - block).abs() < 1e-9);
    assert!((play_at(f64::NAN) - block).abs() < 1e-9);
    assert!((play_at(99.0) - 2.0).abs() < 1e-9, "past the end clamps to the duration");
}

#[test]
fn resampled_clip_is_cached_and_shared_across_plays() {
    let r = rig();
    let p = r.wav_at("cd.wav", 44100, 44100, 0.3); // 1 s at 44.1 kHz on a 48 kHz device
    let a = r.h.play(req(&p));
    r.started(a);
    assert_eq!(r.h.resample_count(), 1);
    let b = r.h.play(req(&p)); // a second pad, same path, while the first plays
    r.started(b);
    r.h.stop_path(&p);
    r.finished();
    r.finished();
    let c = r.h.play(req(&p));
    match r.next_adopting() {
        EngineEvent::VoiceStarted { voice, duration_s, .. } => {
            assert_eq!(voice, c);
            assert!((duration_s - 1.0).abs() < 1e-3, "{duration_s}");
        }
        e => panic!("{e:?}"),
    }
    assert_eq!(r.h.resample_count(), 1, "no second resample at the same rate");
    close(last(&r.pump(1024)).0, 0.3f32.tanh());
    // unload evicts the resampled copy too.
    r.h.unload(&p);
    r.finished();
    let d = r.h.play(req(&p));
    r.started(d);
    assert_eq!(r.h.resample_count(), 2);
}

#[test]
fn dropping_the_last_handle_stops_and_joins_the_engine_thread() {
    let r = rig();
    let p = r.wav("a.wav", RATE, 0.3);
    let id = r.h.play(req(&p));
    r.started(id);
    let running = r.h.running_flag();
    let clone = r.h.clone();
    assert!(running.load(Ordering::SeqCst));
    let Rig { h, ev, sink, dir, .. } = r;
    drop(h);
    assert!(running.load(Ordering::SeqCst), "a clone still holds the engine");
    let t = Instant::now();
    drop(clone);
    assert!(t.elapsed() < Duration::from_secs(1), "join took {:?}", t.elapsed());
    assert!(!running.load(Ordering::SeqCst), "engine thread still running after the last handle dropped");
    assert!(sink.pump(DEV, 16).is_empty(), "device stream closed on shutdown");
    drop((ev, dir));
}

#[test]
fn engine_panic_reports_error_and_marks_the_handle_dead() {
    let r = rig();
    let p = r.wav("a.wav", RATE, 0.3);
    let id = r.h.play(req(&p));
    r.started(id);
    r.h.inject_panic();
    match r.next() {
        EngineEvent::EngineError(reason) => assert!(reason.contains("injected test panic"), "{reason}"),
        e => panic!("{e:?}"),
    }
    let snap = r.h.snapshot();
    assert!(snap.engine_dead && snap.voices.is_empty());
    let id = r.h.play(req(&p));
    assert!(id > 0);
    assert_eq!(r.next(), EngineEvent::PlayFailed { path: p, reason: "audio engine stopped".into() });
    // Exactly one EngineError.
    assert!(r.ev.recv_timeout(Duration::from_millis(20)).is_err());
    let running = r.h.running_flag();
    drop(r);
    assert!(!running.load(Ordering::SeqCst));
}

// ---- trim, fades and silence analysis (pad features) ----

fn write_wav_fn(path: &Path, rate: u32, frames: usize, f: impl Fn(usize) -> f32) {
    let spec = hound::WavSpec { channels: 1, sample_rate: rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..frames {
        w.write_sample(f(i)).unwrap();
    }
    w.finalize().unwrap();
}

fn started_duration(r: &Rig, id: u64) -> f64 {
    match r.next_adopting() {
        EngineEvent::VoiceStarted { voice, duration_s, .. } if voice == id => duration_s,
        e => panic!("expected VoiceStarted({id}), got {e:?}"),
    }
}

fn finished_at(e: EngineEvent) -> (u64, f64, bool) {
    match e {
        EngineEvent::VoiceFinished { voice, position_s, ended, .. } => (voice, position_s, ended),
        e => panic!("expected VoiceFinished, got {e:?}"),
    }
}

const BLOCK_S: f64 = 256.0 / RATE as f64;

#[test]
fn trimmed_region_plays_start_to_end_exactly_with_absolute_position() {
    let r = rig();
    let p = r.wav("trim.wav", RATE, 0.2);
    let id = r.h.play(PlayRequest { start_seconds: 0.25, end_seconds: Some(0.5), ..req(&p) });
    assert!((started_duration(&r, id) - 0.5).abs() < 1e-9, "duration is the region end (absolute)");
    let first = r.pump(6000);
    assert_eq!(first[0], 0.0);
    assert!(first[2..].iter().all(|s| *s != 0.0));
    let v = r.h.snapshot().voices[0].clone();
    assert!((v.position_s - 0.375).abs() < 1e-9, "absolute file position: {}", v.position_s);
    assert!((v.duration_s - 0.5).abs() < 1e-9);
    let rest = r.pump(10000);
    // 12000 region frames: 6000 above, 6000 here, then silence to the sample.
    assert!(rest[..6000 * 2].iter().all(|s| *s != 0.0));
    assert!(rest[6000 * 2..].iter().all(|s| *s == 0.0));
    assert_eq!(finished_at(r.next()), (id, 0.5, true));
}

#[test]
fn looping_trimmed_region_stays_inside_the_region() {
    let r = rig();
    let p = r.wav("loopregion.wav", RATE, 0.2);
    let id = r.h.play(PlayRequest { start_seconds: 0.25, end_seconds: Some(0.5), looping: true, ..req(&p) });
    r.started(id);
    for _ in 0..(RATE / 256) {
        r.pump(256);
        let pos = r.h.snapshot().voices[0].position_s;
        assert!((0.25..=0.5).contains(&pos), "position {pos}");
    }
    let last = r.pump(256);
    assert!(last.iter().all(|s| *s != 0.0), "no gap at the loop point");
    assert!(r.barrier().is_empty(), "a looping region does not finish");
}

#[test]
fn fade_fields_reach_the_voice() {
    let r = rig();
    let p = r.wav("fades.wav", RATE, 0.2);
    let id = r.h.play(PlayRequest { end_seconds: Some(0.5), fade_in_ms: 100, fade_out_ms: 100, ..req(&p) });
    r.started(id);
    let out = r.pump(24000);
    let half = (0.2f32 * 0.5f32.sqrt()).tanh();
    close(out[2400 * 2], half); // halfway through the 100 ms fade-in
    close(out[12000 * 2], 0.2f32.tanh());
    close(out[(24000 - 2400) * 2], half); // halfway through the automatic fade-out
    assert!(out[23999 * 2] < 0.01, "the tail fades to nothing: {}", out[23999 * 2]);
    assert_eq!(finished_at(r.next_with(|| drop(r.pump(256)))), (id, 0.5, true));
}

/// Pumps 256-frame blocks until the output is silent; returns the frames pumped before that.
fn pump_until_silent(r: &Rig) -> usize {
    let mut n = 0;
    while r.pump(256).iter().any(|s| *s != 0.0) {
        n += 256;
        assert!(n < RATE * 10, "never went silent");
    }
    n
}

#[test]
fn fade_out_path_ramps_down_then_finishes_not_ended_at_fade_start() {
    let r = rig();
    let p = r.wav("fadeout.wav", RATE * 2, 0.2);
    let other = r.wav("other.wav", RATE * 2, 0.1);
    let (id, o) = (r.h.play(req(&p)), r.h.play(req(&other)));
    r.started(id);
    r.started(o);
    r.pump_blocks(RATE / 2);
    r.h.fade_out_path(&p, 100);
    assert!(r.barrier().is_empty());
    let mut quieter = Vec::new();
    let mut n = 0;
    loop {
        let b = r.pump(256);
        quieter.push(b[0]);
        n += 256;
        if (b[b.len() - 2] - 0.1f32.tanh()).abs() < 1e-6 {
            break; // only the other voice is left
        }
        assert!(n < RATE, "fade did not finish");
    }
    assert!((4800..=4800 + 512).contains(&n), "fade length {n} frames");
    assert!(quieter.windows(2).all(|w| w[1] <= w[0] + 1e-6), "monotonic: {quieter:?}");
    let (v, pos, ended) = finished_at(r.next());
    assert_eq!((v, ended), (id, false));
    assert!((pos - 0.5).abs() <= BLOCK_S, "position at fade start: {pos}");
    assert_eq!(r.h.snapshot().voices.len(), 1, "the other path keeps playing");
}

#[test]
fn fade_out_all_finishes_every_voice() {
    let r = rig();
    let a = r.wav("a.wav", RATE * 2, 0.2);
    let b = r.wav("b.wav", RATE * 2, 0.1);
    let (x, y) = (r.h.play(req(&a)), r.h.play(PlayRequest { looping: true, ..req(&b) }));
    r.started(x);
    r.started(y);
    r.pump_blocks(RATE / 4);
    r.h.fade_out_all(50);
    assert!(r.barrier().is_empty());
    let n = pump_until_silent(&r);
    assert!(n <= 2400 + 256, "silent within the fade: {n}");
    let got: HashSet<(u64, bool)> = [finished_at(r.next()), finished_at(r.next())].iter().map(|(v, _, e)| (*v, *e)).collect();
    assert_eq!(got, [(x, false), (y, false)].into());
}

#[test]
fn second_fade_out_does_not_lengthen_the_first() {
    let r = rig();
    let p = r.wav("refade.wav", RATE * 2, 0.2);
    let id = r.h.play(req(&p));
    r.started(id);
    r.pump_blocks(RATE / 4);
    r.h.fade_out_path(&p, 100);
    r.h.fade_out_path(&p, 3000);
    r.h.fade_out_all(5000);
    assert!(r.barrier().is_empty());
    let n = pump_until_silent(&r);
    assert!(n <= 4800 + 256, "kept the 100 ms fade: {n}");
    let (v, pos, ended) = finished_at(r.next());
    assert_eq!((v, ended), (id, false));
    assert!((pos - 0.25).abs() <= BLOCK_S, "position of the first fade start: {pos}");
}

#[test]
fn stop_during_fade_is_immediate_and_pause_resume_keeps_the_region() {
    let r = rig();
    let p = r.wav("pause.wav", RATE * 2, 0.2);
    let trimmed = |start: f64| PlayRequest { start_seconds: start, end_seconds: Some(1.5), fade_in_ms: 20, fade_out_ms: 20, ..req(&p) };
    let id = r.h.play(trimmed(0.5));
    r.started(id);
    r.pump_blocks(RATE * 3 / 10);
    r.h.fade_out_path(&p, 1000);
    r.h.stop_path(&p); // pause: immediate even while fading
    let (v, pos, ended) = finished_at(r.next());
    assert_eq!((v, ended), (id, false));
    assert!((pos - 0.8).abs() <= BLOCK_S, "absolute pause position: {pos}");
    assert!(r.pump(256).iter().all(|s| *s == 0.0));
    // Resume: start at the stored absolute position, same region.
    let id = r.h.play(trimmed(pos));
    assert!((started_duration(&r, id) - 1.5).abs() < 1e-9, "a resume reports the same duration (region end)");
    assert!((r.h.snapshot().voices[0].position_s - pos).abs() < 1e-9);
    r.pump_blocks(RATE);
    let (v, pos, ended) = finished_at(r.next_with(|| drop(r.pump(256))));
    assert_eq!((v, pos, ended), (id, 1.5, true));
}

#[test]
fn analyze_silence_finds_first_and_last_sound() {
    let r = rig();
    let path = r.dir.path().join("tone.wav");
    // 0.5 s silence, 1 s of a 440 Hz tone, 0.5 s silence.
    write_wav_fn(&path, RATE as u32, RATE * 2, |i| {
        if (RATE / 2..RATE * 3 / 2).contains(&i) {
            0.5 * (2.0 * std::f32::consts::PI * 440.0 * (i - RATE / 2) as f32 / RATE as f32 + 0.3).sin()
        } else {
            0.0
        }
    });
    let p = path.to_string_lossy().into_owned();
    let check = |(first, last): (f64, f64)| {
        assert!((first - 0.48).abs() <= 0.01, "first {first}");
        assert!((last - 1.62).abs() <= 0.01, "last {last}");
    };
    check(r.h.analyze_silence(&p).unwrap()); // not cached yet: decoded off the engine thread
    let id = r.h.play(req(&p));
    r.started(id);
    check(r.h.analyze_silence(&p).unwrap()); // cached
    // Sound to the very edges clamps to [0, duration].
    let edge = r.wav("edge.wav", RATE, 0.3);
    assert_eq!(r.h.analyze_silence(&edge).unwrap(), (0.0, 1.0));
}

#[test]
fn analyze_silence_reports_silent_and_missing_files() {
    let r = rig();
    let quiet = r.wav("quiet.wav", RATE, 0.001); // -60 dBFS: below the -48 dBFS threshold
    assert_eq!(r.h.analyze_silence(&quiet), Err("no sound found".to_string()));
    let missing = r.dir.path().join("missing.wav").to_string_lossy().into_owned();
    assert!(r.h.analyze_silence(&missing).is_err());
    // The engine still answers commands afterwards.
    assert!(r.barrier().is_empty());
}

// ---- decoding off the engine thread ----

#[test]
fn slow_decode_never_stalls_the_engine_thread() {
    let r = rig();
    let a = r.wav("a.wav", RATE, 0.3);
    let va = r.h.play(req(&a));
    r.started(va);
    let b = r.wav("b.wav", RATE, 0.2);
    r.h.slow_decode(&b, Duration::from_millis(1000));
    let vb = r.h.play(req(&b));
    let t = Instant::now();
    r.decoding(vb);
    // While b decodes: a keeps playing (meters move), a stop and two failing plays are served at once.
    close(last(&r.pump(1024)).0, 0.3f32.tanh());
    assert!(r.h.snapshot().levels.peak_l > 0.0);
    r.h.stop_path(&a);
    assert_eq!(r.finished(), va);
    assert!(r.barrier().is_empty());
    assert!(t.elapsed() < Duration::from_millis(500), "engine stalled for {:?}", t.elapsed());
    // Then b starts by itself once its decode is done.
    r.started(vb);
    assert!(t.elapsed() >= Duration::from_millis(1000));
    close(last(&r.pump(1024)).0, 0.2f32.tanh());
}

#[test]
fn a_start_cancelled_while_decoding_never_plays() {
    let r = rig();
    let warm = r.wav("warm.wav", 100, 0.1); // opens the device
    let w = r.h.play(req(&warm));
    r.started(w);
    r.finished_after_pumping();
    let b = r.wav("b.wav", RATE, 0.5);
    r.h.slow_decode(&b, Duration::from_millis(300));
    let vb = r.h.play(req(&b));
    r.decoding(vb);
    r.h.stop_path(&b);
    assert_eq!(r.next(), EngineEvent::PlayFailed { path: b.clone(), reason: STOPPED_BEFORE_START.into() });
    let end = Instant::now() + Duration::from_millis(600); // well past the decode
    while Instant::now() < end {
        assert!(r.pump(256).iter().all(|s| *s == 0.0), "a cancelled start was heard");
        assert!(r.ev.try_recv().is_err(), "a cancelled start produced an event");
    }
    assert!(r.h.snapshot().voices.is_empty());
    // The decode was still cached: the next press starts with no wait.
    let again = r.h.play(req(&b));
    r.started_now(again);
}

#[test]
fn a_long_uncached_file_starts_from_a_stream_at_once() {
    let r = rig();
    let long = r.wav("long.wav", 10 * RATE, 0.25); // 10 s
    r.h.slow_decode(&long, Duration::from_secs(5)); // its cache decode is far behind
    let id = r.h.play(req(&long));
    r.started_now(id);
    let mut heard = false;
    let end = Instant::now() + Duration::from_millis(500);
    while !heard && Instant::now() < end {
        heard = r.pump(256).iter().any(|s| *s != 0.0);
    }
    assert!(heard, "the stream never produced audio");
}

#[test]
fn preload_fills_the_cache_without_blocking_another_play() {
    let r = rig();
    let warm = r.wav("warm.wav", 100, 0.1); // opens the device so preloads use its rate
    let w = r.h.play(req(&warm));
    r.started(w);
    r.finished_after_pumping();
    let x = r.wav("x.wav", RATE, 0.1);
    let y = r.wav("y.wav", RATE, 0.1);
    let z = r.wav("z.wav", RATE, 0.1);
    r.h.slow_decode(&x, Duration::from_millis(800));
    r.h.slow_decode(&y, Duration::from_millis(800));
    let before = r.h.cache_bytes();
    r.h.preload(vec![x.clone(), y.clone(), x.clone()]);
    // A press of another pad is decoded by the play-only thread, not queued behind the preloads.
    let t = Instant::now();
    let vz = r.h.play(req(&z));
    r.started(vz);
    assert!(t.elapsed() < Duration::from_millis(500), "the play waited {:?} behind preloads", t.elapsed());
    let full = before + 3 * RATE * 4;
    r.wait_snapshot_long(|| r.h.cache_bytes() >= full);
    // Preloaded: both start at once.
    for p in [&x, &y] {
        let id = r.h.play(req(p));
        r.started_now(id);
    }
}
