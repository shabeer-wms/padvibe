use padvibe_lib::audio::engine::{Engine, EngineEvent, EngineHandle, EngineSettings, PlayRequest};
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
}

fn rig() -> Rig {
    let sink = Arc::new(NullSinkFactory::default());
    let h = Engine::start(sink.clone() as Arc<dyn SinkFactory>, EngineSettings::default());
    let ev = h.events();
    Rig { sink, h, ev, dir: tempfile::tempdir().unwrap() }
}

impl Rig {
    /// Mono f32 48 kHz wav of constant `value`.
    fn wav(&self, name: &str, frames: usize, value: f32) -> String {
        let path = self.dir.path().join(name);
        write_wav(&path, frames, value);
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

    /// Next event within 2 s, calling `between` while waiting.
    fn next_with(&self, mut between: impl FnMut()) -> EngineEvent {
        let end = Instant::now() + TIMEOUT;
        while Instant::now() < end {
            between();
            if let Ok(e) = self.ev.recv_timeout(Duration::from_millis(1)) {
                return e;
            }
        }
        panic!("no engine event within 2 s");
    }

    fn next(&self) -> EngineEvent {
        self.next_with(|| {})
    }

    fn started(&self, id: u64) {
        match self.next() {
            EngineEvent::VoiceStarted { voice, .. } if voice == id => {}
            e => panic!("expected VoiceStarted({id}), got {e:?}"),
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
        while fails < 2 {
            match self.next() {
                EngineEvent::PlayFailed { path, .. } if path == missing => fails += 1,
                e => other.push(e),
            }
        }
        other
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

fn write_wav(path: &Path, frames: usize, value: f32) {
    let spec = hound::WavSpec { channels: 1, sample_rate: RATE as u32, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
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
    match r.next() {
        EngineEvent::VoiceStarted { voice, path, duration_s } => {
            assert_eq!((voice, path.as_str()), (id, p.as_str()));
            assert!((duration_s - 0.1).abs() < 1e-9, "{duration_s}");
        }
        e => panic!("{e:?}"),
    }
    let mut heard = false;
    let e = r.next_with(|| heard |= r.pump(256).iter().any(|s| *s != 0.0));
    assert_eq!(e, EngineEvent::VoiceFinished { voice: id, path: p.clone() });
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
    assert_eq!(r.next_with(|| drop(r.pump(256))), EngineEvent::VoiceFinished { voice: id, path: p.clone() });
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
    let mut pumped = 0;
    let e = r.next_with(|| {
        r.pump(256);
        pumped += 256;
    });
    assert_eq!(e, EngineEvent::VoiceFinished { voice: id, path: p });
    assert!(pumped <= 4800 + 256 * 40, "ended {pumped} frames after loop off");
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
    assert_eq!(r.next(), EngineEvent::VoiceFinished { voice: id, path: p });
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
    close(last(&r.pump(256)).0, 0.5f32.tanh());
    r.h.set_master_volume(3.0); // clamped to 1
    close(last(&r.pump(256)).0, 0.5f32.tanh());
    r.h.set_master_volume(f32::NAN); // ignored
    close(last(&r.pump(256)).0, 0.5f32.tanh());
    // Per-voice volume applies live too.
    r.h.set_volume(&p, 0.2);
    assert!(r.barrier().is_empty()); // the engine has forwarded it to the callback
    close(last(&r.pump(256)).0, 0.1f32.tanh());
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
fn device_open_failure_emits_play_failed_and_next_play_works() {
    let r = rig();
    let p = r.wav("a.wav", RATE, 0.3);
    r.sink.fail_next_open();
    r.h.play(req(&p));
    match r.next() {
        EngineEvent::PlayFailed { reason, .. } => assert!(reason.starts_with("cannot open output device"), "{reason}"),
        e => panic!("{e:?}"),
    }
    let mut unknown = req(&p);
    unknown.device_name = Some("No Such Device".into());
    r.h.play(unknown);
    assert!(matches!(r.next(), EngineEvent::PlayFailed { .. }));
    let id = r.h.play(req(&p));
    r.started(id);
}

#[test]
fn render_callback_never_allocates_or_frees() {
    let r = rig();
    let long = r.wav("long.wav", RATE, 0.1);
    let blip = r.wav("blip.wav", 100, 0.1);
    // Open the device and lock the null sink's own mutex once: std may allocate on a mutex's first
    // lock, and that belongs to the test double, not to the callback.
    let w = r.h.play(req(&long));
    r.started(w);
    r.pump(0);
    let (a, b, c) = (r.h.play(req(&long)), r.h.play(req(&long)), r.h.play(req(&blip)));
    for id in [a, b, c] {
        r.started(id);
    }
    r.h.stop_path(&long); // three Removes, two of them behind their Adds
    let stopped: HashSet<u64> = [r.finished(), r.finished(), r.finished()].into();
    assert_eq!(stopped, [w, a, b].into());
    let d = r.h.play(req(&long));
    r.started(d);
    r.h.set_looping(&long, true);
    r.h.set_volume(&long, 0.5);
    r.h.set_filter(&long, FilterType::LowPass, 2000.0);
    r.h.seek_path(&long, 0.25);
    assert!(r.barrier().is_empty()); // every command above is in the callback's queue
    // One pump applies Add x4, Remove x3, loop, volume, filter and seek, and ends the blip.
    ALLOCS.with(|n| n.set(0));
    FREES.with(|n| n.set(0));
    ARMED.with(|x| x.set(true));
    let out = r.pump(512);
    ARMED.with(|x| x.set(false));
    assert_eq!(ALLOCS.with(|n| n.get()), 1, "only the buffer pump returns may allocate");
    assert_eq!(FREES.with(|n| n.get()), 0, "the callback must not free (or drop voices)");
    assert!(out.iter().any(|s| *s != 0.0));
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
        while !last_settled {
            match r.next() {
                EngineEvent::VoiceStarted { voice, .. } => {
                    assert!(started.insert(voice));
                    last_settled |= voice == last_id;
                }
                EngineEvent::VoiceFinished { voice, .. } => assert!(finished.insert(voice), "finished twice: {voice}"),
                EngineEvent::PlayFailed { reason, .. } => {
                    assert_eq!(reason, "too many sounds playing");
                    failed += 1;
                    last_settled = started.len() + failed == 1001;
                }
                e => panic!("{e:?}"),
            }
        }
        r.h.stop_all();
        while finished.len() < started.len() {
            match r.next() {
                EngineEvent::VoiceFinished { voice, .. } => assert!(finished.insert(voice), "finished twice: {voice}"),
                e => panic!("{e:?}"),
            }
        }
        assert_eq!(started, finished);
        assert_eq!(started.len() + failed, 1001);
        assert!(r.h.snapshot().voices.is_empty());
        // Capacity comes back once the callback hands the stopped voices back.
        loop {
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
