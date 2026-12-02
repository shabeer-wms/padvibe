//! The audio engine. Callers talk to an `EngineHandle` that never blocks; one engine thread owns
//! the cache, the sinks and every voice's lifetime; each device callback only mixes.
//!
//! Lessons kept from the old engine's wedges: the callback never ends a stream or a voice (it sets
//! `finished` and writes silence), and it never frees memory: voices go back to the engine thread
//! through a queue and are dropped there. `VoiceFinished` is emitted exactly once, when the engine
//! removes the voice from its table (stop, unload or a reaped natural end).
//!
//! Devices: every native call (open, close, enumerate) runs on a helper thread with a deadline, so
//! the engine thread never waits on a device. Per `play` the engine emits exactly one of
//! `PlayFailed` or `VoiceStarted`, and `VoiceStarted` only once the device callback has adopted
//! the voice (it is audible); each `VoiceStarted` is followed by exactly one `VoiceFinished`.

use std::collections::{HashMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, RecvTimeoutError, Sender};
use rtrb::{Consumer, Producer, PushError, RingBuffer};

use super::cache::{AudioCache, Loaded};
use super::decode::DecodeError;
use super::devices::number_devices;
use super::mixer::{mix_block_smoothed, BlockLevels, MixVoice, Smoothed, Source, VoiceMirror, VoiceParams};
use super::sink::{DeviceInfo, OutputSink, RenderFn, SinkError, SinkFactory};
use super::source::{CachedSource, Region};
use super::stream_source::StreamSource;
use crate::model::FilterType;

/// How often the engine thread services voices when no command arrives.
const TICK: Duration = Duration::from_millis(10);
/// Voices one device holds at once, counting stopped ones not yet handed back.
pub const MAX_VOICES: usize = 64;
const CMD_QUEUE: usize = 1024;
const CACHE_BUDGET: usize = 600 << 20;
const STREAM_THRESHOLD: usize = 100 << 20;
/// A failed open is retried once after this pause ("hardware not running" is often transient).
const OPEN_RETRY_DELAY: Duration = Duration::from_millis(200);

/// `PlayFailed` reason for a play stopped (or unloaded) before its voice started; the controller
/// can treat it as a normal stop rather than an error.
pub const STOPPED_BEFORE_START: &str = "stopped before it started";
const NOT_RESPONDING: &str = "output device not responding";
const DEVICE_LOST: &str = "output device lost";
const ENGINE_STOPPED: &str = "audio engine stopped";

/// Times are absolute file seconds. The voice plays `[start_seconds, end_seconds)` (looping voices
/// loop it; the loop rewinds to `start_seconds`). Everything the engine reports is absolute file
/// seconds: `position_s` (snapshot, `VoiceFinished`) is the cursor, and `duration_s`
/// (`VoiceStarted`, snapshot) is the END of the played region (the trim end, clamped to the file;
/// the file length when untrimmed). So `duration_s - position_s` is always the time left, and a
/// resume (same request, `start_seconds` = stored position) reports the same duration. The
/// controller shows `position - trim_start` and region length `duration - trim_start`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayRequest {
    pub path: String,
    /// None: the system default device.
    pub device_name: Option<String>,
    /// Linear gain in `[0, 1]` (callers apply `taper::position_to_gain` to a fader position).
    pub volume: f32,
    pub looping: bool,
    pub output_channels: Option<Vec<u32>>,
    pub filter_type: FilterType,
    pub filter_hz: f32,
    pub start_seconds: f64,
    /// None: the end of the file.
    pub end_seconds: Option<f64>,
    /// Equal-power fade-in on start (0: only the fixed 10 ms anti-click fade).
    pub fade_in_ms: u32,
    /// Equal-power fade-out ending at the region end (non-looping voices only; 0: none).
    pub fade_out_ms: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EngineEvent {
    VoiceStarted { voice: u64, path: String, duration_s: f64 },
    /// `position_s` is the voice's cursor when it was removed (what a pause stores); `ended` is
    /// true when it played to the end of its source, false when it was stopped.
    VoiceFinished { voice: u64, path: String, position_s: f64, ended: bool },
    PlayFailed { path: String, reason: String },
    DevicesChanged,
    EngineError(String),
    Wedged,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VoiceInfo {
    pub voice: u64,
    pub path: String,
    pub position_s: f64,
    pub duration_s: f64,
    pub looping: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EngineSnapshot {
    pub voices: Vec<VoiceInfo>,
    pub levels: BlockLevels,
    /// The engine thread died (an internal panic); nothing plays until it is restarted.
    pub engine_dead: bool,
}

#[derive(Debug)]
pub struct EngineStartError(pub std::io::Error);

impl std::fmt::Display for EngineStartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cannot start the audio engine thread: {}", self.0)
    }
}

impl std::error::Error for EngineStartError {}

#[derive(Clone, Debug)]
pub struct EngineSettings {
    pub buffer_frames: u32,
    /// Longest a device call (open, close, enumerate) may take, and longest a device with work may
    /// go without running its callback, before it is given up on (`Wedged`, voices stopped).
    pub open_deadline: Duration,
}

impl Default for EngineSettings {
    fn default() -> Self {
        EngineSettings { buffer_frames: 256, open_deadline: Duration::from_secs(5) }
    }
}

enum Cmd {
    Play(u64, PlayRequest),
    StopPath(String),
    StopAll,
    FadeOut(Option<String>, u32),
    Analyze(String, Sender<Result<(f64, f64), String>>),
    Seek(String, f64),
    Looping(String, bool),
    Volume(String, f32),
    Filter(String, FilterType, f32),
    Unload(String),
    Select(Option<String>),
    Refresh,
    Quit,
    #[doc(hidden)]
    Panic,
}

/// What the engine thread sends a device callback. Nothing here frees memory when applied.
enum AudioCmd {
    Add(MixVoice),
    Remove(u64),
    FadeOut(u64, usize),
    Seek(u64, usize),
    Looping(u64, bool),
    Volume(u64, f32),
    Filter(u64, FilterType, f32, u32),
}

/// Last block's levels, written by a callback.
#[derive(Default)]
struct Levels([AtomicU32; 4]);

impl Levels {
    fn store(&self, l: BlockLevels) {
        for (a, v) in self.0.iter().zip([l.peak_l, l.peak_r, l.rms_l, l.rms_r]) {
            a.store(v.to_bits(), Relaxed);
        }
    }

    fn load(&self) -> BlockLevels {
        let [a, b, c, d] = self.0.each_ref().map(|x| f32::from_bits(x.load(Relaxed)));
        BlockLevels { peak_l: a, peak_r: b, rms_l: c, rms_r: d }
    }
}

/// The engine's record of a voice; the audio thread's copy is the `MixVoice`.
struct Entry {
    id: u64,
    path: String,
    device: String,
    rate: u32,
    duration_s: f64,
    looping: bool,
    mirror: Arc<VoiceMirror>,
    seeks_sent: u64,
    /// Position of this voice's `Add` among those sent to its device (1-based).
    seq: u64,
    /// `VoiceStarted` was emitted (the callback adopted the voice).
    announced: bool,
    /// Position when a fade-out was first commanded: reported instead of the cursor.
    faded_at: Option<f64>,
}

impl Entry {
    /// Ended in the callback, with every seek we sent already applied (a seek revives it).
    fn ended(&self) -> bool {
        self.mirror.seeks_applied() == self.seeks_sent && self.mirror.finished()
    }

    fn position_s(&self) -> f64 {
        self.mirror.cursor_frames() as f64 / self.rate as f64
    }

    /// `VoiceFinished` for this entry: a faded-out voice reports where its fade started, not ended.
    fn finished_event(self) -> EngineEvent {
        let (position_s, ended) = match self.faded_at {
            Some(p) => (p, false),
            None => (self.position_s(), self.ended()),
        };
        EngineEvent::VoiceFinished { voice: self.id, path: self.path, position_s, ended }
    }
}

fn ms_to_frames(ms: u32, rate: u32) -> usize {
    (ms as u64 * rate as u64 / 1000) as usize
}

/// −48 dBFS.
const SILENCE_THRESHOLD: f32 = 0.003_981_072;
const SOUND_LEAD_S: f64 = 0.020;
const SOUND_TAIL_S: f64 = 0.120;
const ANALYZE_WAIT: Duration = Duration::from_secs(10);

/// First and last sample above the threshold, by interleaved sample index.
#[derive(Default)]
struct Scan {
    samples: usize,
    first: Option<usize>,
    last: usize,
}

impl Scan {
    fn block(&mut self, b: &[f32]) {
        if let Some(i) = b.iter().position(|s| s.abs() > SILENCE_THRESHOLD) {
            self.first.get_or_insert(self.samples + i);
            let j = b.iter().rposition(|s| s.abs() > SILENCE_THRESHOLD).unwrap_or(i);
            self.last = self.samples + j;
        }
        self.samples += b.len();
    }

    /// `(first sound - 20 ms, last sound + 120 ms)` in seconds, clamped to the file.
    fn bounds(&self, channels: u16, rate: u32) -> Result<(f64, f64), String> {
        let first = self.first.ok_or("no sound found")?;
        let (ch, r) = (channels.max(1) as usize, rate.max(1) as f64);
        let secs = |sample: usize| (sample / ch) as f64 / r;
        let duration = (self.samples / ch) as f64 / r;
        Ok(((secs(first) - SOUND_LEAD_S).max(0.0), (secs(self.last) + SOUND_TAIL_S).min(duration)))
    }
}

/// Runs on its own thread: scans the cached decode, or decodes the file block by block (nothing
/// is kept, so a long file costs no memory and never blocks the engine loop).
fn analyze(path: &str, cached: Option<Arc<super::decode::Decoded>>) -> Result<(f64, f64), String> {
    let mut scan = Scan::default();
    let (channels, rate) = match cached {
        Some(d) => {
            scan.block(&d.samples[..d.frames * d.channels.max(1) as usize]);
            (d.channels, d.sample_rate)
        }
        None => super::decode::decode_blocks(Path::new(path), |b| {
            scan.block(b);
            true
        })
        .map_err(|e| decode_reason(&e).to_string())?,
    };
    scan.bounds(channels, rate)
}

#[derive(Default)]
struct Table {
    voices: Vec<Entry>,
    levels: Vec<Arc<Levels>>,
}

/// Read by `snapshot`. Held only for short, non-blocking work, never across a sink call.
#[derive(Default)]
struct Shared {
    table: Mutex<Table>,
    reaper_paused: AtomicBool,
    dead: AtomicBool,
    /// True while the engine thread runs.
    running: Arc<AtomicBool>,
    /// Mirror of the cache's resample counter (tests).
    resamples: AtomicUsize,
    /// Mirror of the cache's size in bytes (tests).
    cache_bytes: AtomicUsize,
    /// The last enumeration, numbered.
    devices: Mutex<Vec<DeviceInfo>>,
}

fn lock(s: &Shared) -> MutexGuard<'_, Table> {
    s.table.lock().unwrap_or_else(|e| e.into_inner())
}

/// Cheap to clone. Dropping the last clone stops the engine thread and joins it.
#[derive(Clone)]
pub struct EngineHandle {
    inner: Arc<Inner>,
}

struct Inner {
    tx: Sender<Cmd>,
    /// Lets the handle itself report a play the dead engine cannot.
    ev_tx: Sender<EngineEvent>,
    events: Receiver<EngineEvent>,
    shared: Arc<Shared>,
    master: Arc<AtomicU32>,
    next_id: AtomicU64,
    thread: Option<JoinHandle<()>>,
    /// Disconnects when the engine thread has finished.
    exited: Receiver<()>,
    join_timeout: Duration,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Quit);
        // Closing a real stream can block: wait at most the open deadline, then let it go.
        match self.exited.recv_timeout(self.join_timeout) {
            Err(RecvTimeoutError::Timeout) => {
                tracing::error!(timeout = ?self.join_timeout, "audio engine thread did not stop; detaching it");
            }
            _ => {
                if let Some(t) = self.thread.take() {
                    let _ = t.join();
                }
            }
        }
    }
}

pub struct Engine;

impl Engine {
    /// Spawns the engine thread. It stops (and is joined) when the last handle is dropped.
    pub fn start(factory: Arc<dyn SinkFactory>, settings: EngineSettings) -> Result<EngineHandle, EngineStartError> {
        let (tx, rx) = unbounded();
        let (ev_tx, events) = unbounded();
        let (exited_tx, exited) = crossbeam_channel::bounded::<()>(0);
        let shared = Arc::new(Shared { running: Arc::new(AtomicBool::new(true)), ..Default::default() });
        let master = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        // Shutdown waits up to one deadline for device closes; allow for that plus a slow step.
        let join_timeout = settings.open_deadline * 2;
        let (job_tx, job_rx) = unbounded();
        let mut worker = Worker {
            factory,
            settings,
            cache: AudioCache::new(CACHE_BUDGET, STREAM_THRESHOLD),
            devices: HashMap::new(),
            shared: shared.clone(),
            master: master.clone(),
            events: ev_tx.clone(),
            selected: None,
            jobs: HashMap::new(),
            abandoned: HashMap::new(),
            next_job: 0,
            job_tx,
            job_rx,
            listed: false,
        };
        let running = shared.running.clone();
        let thread = thread::Builder::new()
            .name("padvibe-engine".into())
            .spawn(move || {
                let _exited = exited_tx; // dropped last: tells the joiner we are done
                worker.run(rx);
                // Streams close on helper threads; a stuck one is left behind, not waited for.
                let _ = catch_unwind(AssertUnwindSafe(|| worker.shutdown()));
                drop(worker);
                running.store(false, SeqCst);
            })
            .map_err(EngineStartError)?;
        Ok(EngineHandle {
            inner: Arc::new(Inner {
                tx,
                ev_tx,
                events,
                shared,
                master,
                next_id: AtomicU64::new(1),
                thread: Some(thread),
                exited,
                join_timeout,
            }),
        })
    }
}

/// Gain in `[0, 1]`; non-finite becomes silence.
fn sane_volume(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

impl EngineHandle {
    /// Returns the voice id at once; `VoiceStarted` (or `PlayFailed`) follows from the engine thread.
    /// When the engine is dead the id is still returned, with an immediate `PlayFailed`.
    pub fn play(&self, req: PlayRequest) -> u64 {
        let id = self.inner.next_id.fetch_add(1, Relaxed);
        if self.inner.shared.dead.load(SeqCst) {
            let _ = self.inner.ev_tx.send(EngineEvent::PlayFailed { path: req.path, reason: ENGINE_STOPPED.into() });
        } else {
            self.send(Cmd::Play(id, req));
        }
        id
    }

    pub fn stop_path(&self, path: &str) {
        self.send(Cmd::StopPath(path.into()));
    }

    pub fn stop_all(&self) {
        self.send(Cmd::StopAll);
    }

    /// Ramps the path's voices to silence over `ms` (equal-power), then finishes them:
    /// `VoiceFinished { ended: false }` with the position where the fade started. A voice already
    /// fading keeps the shorter of its remaining time and `ms`. Plays still waiting for their
    /// device are dropped (`PlayFailed`, `STOPPED_BEFORE_START`). `stop_path` stays immediate.
    pub fn fade_out_path(&self, path: &str, ms: u32) {
        self.send(Cmd::FadeOut(Some(path.into()), ms));
    }

    /// `fade_out_path` for every voice.
    pub fn fade_out_all(&self, ms: u32) {
        self.send(Cmd::FadeOut(None, ms));
    }

    /// `(first_sound_s, last_sound_s)` in file seconds: the first sample above −48 dBFS minus
    /// 20 ms (min 0) and the last one plus 120 ms (max the duration); `Err("no sound found")`
    /// for a silent file. The engine thread only looks the path up in its cache; the scan (or a
    /// block-by-block decode of an uncached file) runs on a helper thread, so stop and seek are
    /// never starved. Blocks the caller until the answer, at most 10 s.
    pub fn analyze_silence(&self, path: &str) -> Result<(f64, f64), String> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send(Cmd::Analyze(path.into(), tx));
        match rx.recv_timeout(ANALYZE_WAIT) {
            Ok(r) => r,
            Err(RecvTimeoutError::Timeout) => Err("audio analysis timed out".into()),
            Err(RecvTimeoutError::Disconnected) => Err(ENGINE_STOPPED.into()),
        }
    }

    /// Clamped to `[0, duration]`; clears `finished` on a voice that ended but is not reaped yet.
    pub fn seek_path(&self, path: &str, seconds: f64) {
        self.send(Cmd::Seek(path.into(), seconds));
    }

    pub fn set_looping(&self, path: &str, on: bool) {
        self.send(Cmd::Looping(path.into(), on));
    }

    /// `volume` is linear GAIN in `[0, 1]` (non-finite is 0, out of range is clamped); callers
    /// convert a fader position with `taper::position_to_gain`. Applied smoothly (10 ms).
    pub fn set_volume(&self, path: &str, volume: f32) {
        self.send(Cmd::Volume(path.into(), sane_volume(volume)));
    }

    pub fn set_filter(&self, path: &str, kind: FilterType, hz: f32) {
        self.send(Cmd::Filter(path.into(), kind, hz));
    }

    /// Linear GAIN clamped to 0..=1 (callers apply `taper::position_to_gain`); non-finite values
    /// are ignored. Each device bus glides to it from the next block (10 ms).
    pub fn set_master_volume(&self, v: f32) {
        if v.is_finite() {
            self.inner.master.store(v.clamp(0.0, 1.0).to_bits(), Relaxed);
        }
    }

    /// Stops the path's voices and drops its decoded audio from the cache.
    pub fn unload(&self, path: &str) {
        self.send(Cmd::Unload(path.into()));
    }

    pub fn snapshot(&self) -> EngineSnapshot {
        if self.inner.shared.dead.load(SeqCst) {
            return EngineSnapshot { engine_dead: true, ..Default::default() };
        }
        let t = lock(&self.inner.shared);
        let voices = t
            .voices
            .iter()
            .filter(|e| e.announced)
            .map(|e| VoiceInfo {
                voice: e.id,
                path: e.path.clone(),
                position_s: e.position_s(),
                duration_s: e.duration_s,
                looping: e.looping,
            })
            .collect();
        let levels = t.levels.iter().map(|l| l.load()).fold(BlockLevels::default(), |a, b| BlockLevels {
            peak_l: a.peak_l.max(b.peak_l),
            peak_r: a.peak_r.max(b.peak_r),
            rms_l: a.rms_l.max(b.rms_l),
            rms_r: a.rms_r.max(b.rms_r),
        });
        EngineSnapshot { voices, levels, engine_dead: false }
    }

    /// The output device for plays that name none (None: the system default). Voices already
    /// playing stay on their device; the new one is opened now so the next play starts at once.
    pub fn select_device(&self, name: Option<String>) {
        self.send(Cmd::Select(name));
    }

    /// The last enumeration: sorted by name, ids are positions (they change with the list).
    pub fn devices(&self) -> Vec<DeviceInfo> {
        self.inner.shared.devices.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Enumerates again (off the engine thread); `DevicesChanged` follows if the list changed.
    pub fn refresh_devices(&self) {
        self.send(Cmd::Refresh);
    }

    /// Engine events. Receivers are clones of one queue: each event goes to one of them.
    pub fn events(&self) -> Receiver<EngineEvent> {
        self.inner.events.clone()
    }

    /// Test hook: while paused, voices that ended stay listed (lets tests see who reaps them).
    #[doc(hidden)]
    pub fn pause_reaper(&self, paused: bool) {
        self.inner.shared.reaper_paused.store(paused, SeqCst);
    }

    /// Test hook: true while the engine thread runs.
    #[doc(hidden)]
    pub fn running_flag(&self) -> Arc<AtomicBool> {
        self.inner.shared.running.clone()
    }

    /// Test hook: whole-clip resamples the engine's cache has done.
    #[doc(hidden)]
    pub fn resample_count(&self) -> usize {
        self.inner.shared.resamples.load(SeqCst)
    }

    /// Test hook: bytes held by the engine's decode cache.
    #[doc(hidden)]
    pub fn cache_bytes(&self) -> usize {
        self.inner.shared.cache_bytes.load(SeqCst)
    }

    /// Test hook: makes the engine thread panic.
    #[doc(hidden)]
    pub fn inject_panic(&self) {
        self.send(Cmd::Panic);
    }

    fn send(&self, cmd: Cmd) {
        // Fails only once the engine thread is gone; a dead engine is reported by `play`/`snapshot`.
        let _ = self.inner.tx.send(cmd);
    }
}


/// What a device callback tells the engine thread, through atomics only.
#[derive(Default)]
struct CallbackStats {
    /// Callbacks run so far; a stalled device stops counting.
    beats: AtomicU64,
    /// `Add` commands applied so far, in the order they were sent.
    adopted: AtomicU64,
}

/// One open output stream, seen from the engine thread.
struct Device {
    sink: Box<dyn OutputSink>,
    rate: u32,
    cmds: Producer<AudioCmd>,
    /// Commands waiting for room in `cmds`, kept in order.
    pending: VecDeque<AudioCmd>,
    returned: Consumer<MixVoice>,
    /// Voices sent and not yet handed back. Capped at MAX_VOICES, so the callback's voice list
    /// and its return queue can never fill up.
    in_flight: usize,
    levels: Arc<Levels>,
    stats: Arc<CallbackStats>,
    adds_sent: u64,
    /// Last beat count seen, and when it last moved (or the device last had nothing to do).
    beat_seen: (u64, Instant),
    /// Opened as the default-device fallback for a different name than its key.
    fallback: bool,
}

impl Device {
    fn send(&mut self, cmd: AudioCmd) {
        if self.pending.is_empty() {
            match self.cmds.push(cmd) {
                Ok(()) => return,
                Err(PushError::Full(cmd)) => self.pending.push_back(cmd),
            }
        } else {
            self.pending.push_back(cmd);
        }
    }

    fn service(&mut self) {
        while let Ok(voice) = self.returned.pop() {
            drop(voice); // freed here, on the engine thread
            self.in_flight -= 1;
        }
        while let Some(cmd) = self.pending.pop_front() {
            if let Err(PushError::Full(cmd)) = self.cmds.push(cmd) {
                self.pending.push_front(cmd);
                break;
            }
        }
    }

    /// Has voices (or voices to hand back) but its callback has not run for `limit`.
    fn stalled(&mut self, now: Instant, limit: Duration) -> bool {
        let beats = self.stats.beats.load(Relaxed);
        if beats != self.beat_seen.0 || self.in_flight == 0 {
            self.beat_seen = (beats, now);
        }
        now.duration_since(self.beat_seen.1) > limit
    }
}

/// Opens a device stream. Touches no engine state: it runs on a helper thread.
fn open_device(factory: &dyn SinkFactory, name: &str, buffer_frames: u32, want_channels: Option<u16>, master: &Arc<AtomicU32>) -> Result<Device, SinkError> {
    let (cmds, cmd_rx) = RingBuffer::new(CMD_QUEUE);
    let (ret_tx, returned) = RingBuffer::new(MAX_VOICES);
    let levels = Arc::new(Levels::default());
    let stats = Arc::new(CallbackStats::default());
    let channels = Arc::new(AtomicUsize::new(0));
    let rate_cell = Arc::new(AtomicU32::new(0));
    let mut render = Render {
        cmds: cmd_rx,
        returned: ret_tx,
        voices: Vec::with_capacity(MAX_VOICES),
        master: master.clone(),
        master_gain: Smoothed::new(1.0, 0),
        master_rate: 0,
        rate: rate_cell.clone(),
        levels: levels.clone(),
        channels: channels.clone(),
        stats: stats.clone(),
    };
    let f: RenderFn = Box::new(move |out| render.run(out));
    let sink = factory.open(name, buffer_frames, want_channels, f)?;
    let (rate, ch) = (sink.sample_rate(), sink.channels());
    if rate == 0 || ch == 0 {
        return Err(SinkError::Open(format!("device reports {rate} Hz, {ch} channels")));
    }
    rate_cell.store(rate, Relaxed); // before `channels`, whose Release publishes it
    channels.store(ch as usize, Release);
    let beat_seen = (0, Instant::now());
    Ok(Device { sink, rate, cmds, pending: VecDeque::new(), returned, in_flight: 0, levels, stats, adds_sent: 0, beat_seen, fallback: false })
}

/// Opens `key` ("" is the system default) the way the old engine recovered from PaMacCore -9986:
/// retry once after 200 ms; then, if nothing plays anywhere, rebuild the host and look the name up
/// again; finally fall back to the default device with 2 channels (the returned device is then
/// marked `fallback`). Runs on a helper thread; `idle` is asked at the moment of failure, and
/// `progress` restarts the engine's deadline before each new attempt.
fn open_with_recovery(factory: &dyn SinkFactory, key: &str, buffer_frames: u32, master: &Arc<AtomicU32>, idle: &dyn Fn() -> bool, progress: &dyn Fn()) -> Result<Device, String> {
    let name = if key.is_empty() { factory.default_name().ok_or("no audio output device")? } else { key.to_string() };
    let open = |name: &str, channels: Option<u16>| {
        open_device(factory, name, buffer_frames, channels, master).inspect_err(|e| tracing::warn!(device = name, error = %e, "cannot open output device"))
    };
    if let Ok(d) = open(&name, None) {
        return Ok(d);
    }
    thread::sleep(OPEN_RETRY_DELAY);
    progress();
    if let Ok(d) = open(&name, None) {
        tracing::warn!(device = %name, "device accepted the stream on a plain retry");
        return Ok(d);
    }
    if idle() {
        progress();
        factory.rebuild();
        progress();
        if factory.list().iter().any(|d| d.name == name) {
            progress();
            if let Ok(d) = open(&name, None) {
                tracing::warn!(device = %name, "device opened after rebuilding the audio host");
                return Ok(d);
            }
        } else {
            tracing::warn!(device = %name, "device is no longer present");
        }
    }
    progress();
    let fallback = factory.default_name().ok_or("no audio output device")?;
    tracing::warn!(device = %name, %fallback, "falling back to the default output device with 2 channels");
    open(&fallback, Some(2))
        .map(|mut d| {
            d.fallback = fallback != name;
            d
        })
        .map_err(|e| format!("cannot open output device: {e}"))
}

/// State owned by one device callback. `run` must not allocate, free, lock, log or block.
struct Render {
    cmds: Consumer<AudioCmd>,
    returned: Producer<MixVoice>,
    voices: Vec<MixVoice>,
    master: Arc<AtomicU32>,
    /// This bus's smoothed master gain; rebuilt at the device rate on the first block.
    master_gain: Smoothed,
    master_rate: u32,
    rate: Arc<AtomicU32>,
    levels: Arc<Levels>,
    channels: Arc<AtomicUsize>,
    stats: Arc<CallbackStats>,
}

impl Render {
    fn run(&mut self, out: &mut [f32]) {
        self.stats.beats.fetch_add(1, Relaxed);
        while let Ok(cmd) = self.cmds.pop() {
            self.apply(cmd);
        }
        let channels = self.channels.load(Acquire);
        let rate = self.rate.load(Relaxed);
        let target = f32::from_bits(self.master.load(Relaxed));
        if self.master_rate != rate {
            self.master_rate = rate;
            self.master_gain = Smoothed::new(target, rate); // a new bus starts at the master, no ramp
        } else {
            self.master_gain.set_target(target);
        }
        let lv = mix_block_smoothed(&mut self.voices, &mut self.master_gain, out, channels);
        self.levels.store(lv);
    }

    fn voice(&mut self, id: u64) -> Option<&mut MixVoice> {
        self.voices.iter_mut().find(|v| v.id == id)
    }

    fn apply(&mut self, cmd: AudioCmd) {
        match cmd {
            AudioCmd::Add(mut v) => {
                if self.voices.len() < self.voices.capacity() {
                    self.voices.push(v);
                } else {
                    // Unreachable given the engine's in-flight cap; end it so the engine reaps it.
                    v.finished = true;
                    v.publish();
                    self.give_back(v);
                }
                self.stats.adopted.fetch_add(1, Release);
            }
            AudioCmd::Remove(id) => {
                if let Some(i) = self.voices.iter().position(|v| v.id == id) {
                    let v = self.voices.swap_remove(i);
                    self.give_back(v);
                }
            }
            AudioCmd::Seek(id, frame) => {
                if let Some(v) = self.voice(id) {
                    v.seek(frame);
                }
            }
            AudioCmd::FadeOut(id, frames) => {
                if let Some(v) = self.voice(id) {
                    v.fade_out(frames);
                }
            }
            AudioCmd::Looping(id, on) => {
                if let Some(v) = self.voice(id) {
                    v.looping = on;
                }
            }
            AudioCmd::Volume(id, vol) => {
                if let Some(v) = self.voice(id) {
                    v.volume.set_target(vol);
                }
            }
            AudioCmd::Filter(id, kind, hz, rate) => {
                if let Some(v) = self.voice(id) {
                    v.set_filter(kind, hz, rate);
                }
            }
        }
    }

    fn give_back(&mut self, v: MixVoice) {
        if let Err(PushError::Full(v)) = self.returned.push(v) {
            // ponytail: unreachable (in-flight voices <= queue size); leaking beats freeing here.
            std::mem::forget(v);
        }
    }
}

/// Short reasons for the UI; details go to the log.
fn decode_reason(e: &DecodeError) -> &'static str {
    match e {
        DecodeError::Io(io) if io.kind() == std::io::ErrorKind::NotFound => "file not found",
        DecodeError::Io(_) => "cannot read file",
        DecodeError::Unsupported => "unsupported audio format",
        DecodeError::Corrupt(_) => "corrupt or unreadable audio file",
        DecodeError::Empty => "audio file is empty",
    }
}

/// A device call running on a helper thread.
#[derive(Debug)]
enum JobKind {
    Open(String),
    Close(String),
    List,
}

enum JobMsg {
    /// The job started another attempt: its deadline restarts.
    Progress,
    Opened(Result<Device, String>),
    Closed,
    Listed(Vec<DeviceInfo>),
    Panicked,
}

struct Job {
    kind: JobKind,
    deadline: Instant,
}

/// A device by the name plays ask for ("" is the system default).
enum Slot {
    /// Being opened; plays wait here in order.
    Opening(Vec<(u64, PlayRequest)>),
    Open(Device),
}

struct Worker {
    factory: Arc<dyn SinkFactory>,
    settings: EngineSettings,
    cache: AudioCache,
    // ponytail: devices stay open until they fail or the engine stops; idle-close when it matters.
    devices: HashMap<String, Slot>,
    shared: Arc<Shared>,
    master: Arc<AtomicU32>,
    events: Sender<EngineEvent>,
    /// Device for plays that name none (None: the system default).
    selected: Option<String>,
    jobs: HashMap<u64, Job>,
    /// Jobs past their deadline. Their device stays unusable until the stuck call returns, so a
    /// wedged device never piles up threads.
    abandoned: HashMap<u64, JobKind>,
    next_job: u64,
    job_tx: Sender<(u64, JobMsg)>,
    job_rx: Receiver<(u64, JobMsg)>,
    /// The first enumeration has come back.
    listed: bool,
}

impl Worker {
    fn run(&mut self, rx: Receiver<Cmd>) {
        let jobs = self.job_rx.clone();
        self.spawn_list();
        loop {
            let step = catch_unwind(AssertUnwindSafe(|| {
                crossbeam_channel::select! {
                    recv(rx) -> m => match m {
                        Ok(Cmd::Quit) | Err(_) => return false,
                        Ok(cmd) => self.handle(cmd),
                    },
                    recv(jobs) -> m => if let Ok((id, msg)) = m {
                        self.job_done(id, msg);
                    },
                    default(TICK) => {}
                }
                self.service();
                true
            }));
            match step {
                Ok(true) => {}
                Ok(false) => return,
                Err(panic) => {
                    let reason = panic
                        .downcast_ref::<&str>()
                        .map(|s| s.to_string())
                        .or_else(|| panic.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "unknown panic".into());
                    tracing::error!(%reason, "audio engine thread panicked; engine stopped");
                    self.shared.dead.store(true, SeqCst);
                    self.emit(EngineEvent::EngineError(format!("audio engine stopped: {reason}")));
                    // Plays already queued would otherwise vanish silently.
                    while let Ok(cmd) = rx.try_recv() {
                        if let Cmd::Play(_, req) = cmd {
                            self.emit(EngineEvent::PlayFailed { path: req.path, reason: ENGINE_STOPPED.into() });
                        }
                    }
                    let _ = catch_unwind(AssertUnwindSafe(|| self.fail_unstarted()));
                    return;
                }
            }
        }
    }

    /// Reports plays that never started (queued behind an open, or not yet adopted by their
    /// callback) as failed: the engine is going away.
    fn fail_unstarted(&mut self) {
        for slot in self.devices.values_mut() {
            if let Slot::Opening(plays) = slot {
                for (_, req) in plays.drain(..) {
                    let _ = self.events.send(EngineEvent::PlayFailed { path: req.path, reason: ENGINE_STOPPED.into() });
                }
            }
        }
        for e in self.take_where(|e| !e.announced) {
            self.emit(EngineEvent::PlayFailed { path: e.path, reason: ENGINE_STOPPED.into() });
        }
    }

    /// Closes every device on helper threads and waits up to one deadline for them.
    fn shutdown(&mut self) {
        self.fail_unstarted();
        let keys: Vec<String> = self.devices.keys().cloned().collect();
        for key in keys {
            if let Some(Slot::Open(dev)) = self.devices.remove(&key) {
                self.close_device(key, dev);
            }
        }
        let end = Instant::now() + self.settings.open_deadline;
        while self.jobs.values().any(|j| matches!(j.kind, JobKind::Close(_))) {
            let Ok((id, msg)) = self.job_rx.recv_deadline(end) else {
                tracing::error!("an output stream did not close in time; leaving it behind");
                break;
            };
            if matches!(msg, JobMsg::Progress) {
                continue;
            }
            self.jobs.remove(&id);
            if let JobMsg::Opened(Ok(dev)) = msg {
                // A device that finished opening during shutdown: close it without waiting.
                let _ = thread::Builder::new().name("padvibe-audio-close".into()).spawn(move || drop(dev));
            }
        }
    }

    fn emit(&self, e: EngineEvent) {
        // ponytail: unbounded; the controller drains it. Bound it if a stuck reader ever matters.
        let _ = self.events.send(e);
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Play(id, req) => self.try_play(id, req),
            Cmd::StopPath(path) => {
                self.drop_queued(Some(&path));
                self.remove_where(|e| e.path == path);
            }
            Cmd::StopAll => {
                self.drop_queued(None);
                self.remove_where(|_| true);
            }
            Cmd::FadeOut(path, ms) => {
                self.drop_queued(path.as_deref());
                let mut t = lock(&self.shared);
                for e in t.voices.iter_mut().filter(|e| path.as_ref().is_none_or(|p| *p == e.path)) {
                    if e.faded_at.is_none() {
                        e.faded_at = Some(e.position_s());
                    }
                    if let Some(Slot::Open(d)) = self.devices.get_mut(&e.device) {
                        d.send(AudioCmd::FadeOut(e.id, ms_to_frames(ms, e.rate)));
                    }
                }
            }
            Cmd::Analyze(path, reply) => {
                // ponytail: one short-lived thread per request; detection is a rare, user-driven click.
                let cached = self.cache.peek(Path::new(&path));
                let spawned = thread::Builder::new().name("padvibe-analyze".into()).spawn(move || {
                    let r = catch_unwind(AssertUnwindSafe(|| analyze(&path, cached))).unwrap_or_else(|_| Err("could not analyze this file".into()));
                    let _ = reply.send(r);
                });
                if let Err(e) = spawned {
                    tracing::error!(error = %e, "cannot spawn the analysis thread"); // the caller sees a disconnect
                }
            }
            Cmd::Unload(path) => {
                self.drop_queued(Some(&path));
                self.remove_where(|e| e.path == path);
                self.cache.evict(Path::new(&path));
            }
            // Plays still waiting for their device take the change too (`patch_queued`).
            Cmd::Seek(path, secs) => {
                // NaN and negatives go to 0; huge values saturate and the source clamps them.
                self.patch_queued(&path, |r| r.start_seconds = secs.max(0.0));
                self.for_path(&path, |e| {
                    e.seeks_sent += 1;
                    AudioCmd::Seek(e.id, (secs.max(0.0) * e.rate as f64) as usize)
                });
            }
            Cmd::Looping(path, on) => {
                self.patch_queued(&path, |r| r.looping = on);
                self.for_path(&path, |e| {
                    e.looping = on;
                    AudioCmd::Looping(e.id, on)
                });
            }
            Cmd::Volume(path, v) => {
                self.patch_queued(&path, |r| r.volume = v);
                self.for_path(&path, |e| AudioCmd::Volume(e.id, v));
            }
            Cmd::Filter(path, kind, hz) => {
                self.patch_queued(&path, |r| (r.filter_type, r.filter_hz) = (kind, hz));
                self.for_path(&path, |e| AudioCmd::Filter(e.id, kind, hz, e.rate));
            }
            Cmd::Select(name) => {
                self.selected = name;
                let key = self.selected.clone().unwrap_or_default();
                self.retry_fallbacks(); // the device may be back; the list is refreshed below
                if !self.devices.contains_key(&key) {
                    if let Err(reason) = self.start_open(&key) {
                        tracing::warn!(device = %key, %reason, "cannot open the selected device");
                    }
                } else if matches!(self.devices.get(&key), Some(Slot::Open(d)) if d.fallback) {
                    self.spawn_list(); // still on a fallback: `listed` retries once the name shows up
                }
            }
            Cmd::Refresh => self.spawn_list(),
            Cmd::Quit => {}
            Cmd::Panic => panic!("injected test panic"),
        }
    }

    fn try_play(&mut self, id: u64, req: PlayRequest) {
        let played = catch_unwind(AssertUnwindSafe(|| self.play(id, &req)));
        let failure = match played {
            Ok(Ok(())) => None,
            Ok(Err(reason)) => Some(reason),
            Err(_) => Some("could not play this file".to_string()),
        };
        if let Some(reason) = failure {
            tracing::warn!(path = %req.path, %reason, "play failed");
            self.emit(EngineEvent::PlayFailed { path: req.path, reason });
        }
    }

    /// Starts the voice, or queues the play behind its device's open.
    fn play(&mut self, id: u64, req: &PlayRequest) -> Result<(), String> {
        let path = Path::new(&req.path);
        let failed = |e: DecodeError| {
            tracing::debug!(path = %req.path, error = %e, "decode failed");
            decode_reason(&e).to_string()
        };
        let loaded = self.cache.get_or_load(path).map_err(failed)?; // fail before opening a device
        let key = req.device_name.clone().or_else(|| self.selected.clone()).unwrap_or_default();
        let rate = match self.devices.get_mut(&key) {
            Some(Slot::Open(d)) => d.rate,
            Some(Slot::Opening(plays)) => {
                plays.push((id, req.clone()));
                return Ok(());
            }
            None => {
                self.start_open(&key)?;
                if let Some(Slot::Opening(plays)) = self.devices.get_mut(&key) {
                    plays.push((id, req.clone()));
                }
                return Ok(());
            }
        };
        // Resampled once per path and rate, then shared by every voice (counted in the cache budget).
        let loaded = match loaded {
            Loaded::Cached(d) if d.sample_rate != rate => self.cache.get_at_rate(path, rate).map_err(failed)?,
            other => other,
        };
        self.shared.resamples.store(self.cache.resample_count(), SeqCst);
        let Some(Slot::Open(dev)) = self.devices.get_mut(&key) else {
            return Err("output device closed".into());
        };
        if dev.in_flight >= MAX_VOICES {
            return Err("too many sounds playing".into());
        }
        let source: Box<dyn Source> = match loaded {
            Loaded::Cached(d) => Box::new(CachedSource::new(d, rate)),
            Loaded::Stream(info) => Box::new(StreamSource::open(info, rate, rate as usize).map_err(|_| "cannot read file")?),
        };
        let frame_at = |s: f64| if s.is_finite() { (s.max(0.0) * rate as f64) as usize } else { 0 };
        let end = req.end_seconds.filter(|e| e.is_finite()).map(frame_at);
        let source: Box<dyn Source> = Box::new(Region::new(source, frame_at(req.start_seconds), end));
        let end_frame = source.total_frames();
        let params = VoiceParams {
            volume: sane_volume(req.volume),
            looping: req.looping,
            out_channels: req.output_channels.clone(),
            filter_type: req.filter_type,
            filter_freq: req.filter_hz,
            fade_in_frames: ms_to_frames(req.fade_in_ms, rate),
            fade_out_frames: ms_to_frames(req.fade_out_ms, rate),
        };
        let voice = MixVoice::new(id, source, params, rate);
        let mirror = voice.mirror();
        dev.send(AudioCmd::Add(voice));
        dev.in_flight += 1;
        dev.adds_sent += 1;
        let seq = dev.adds_sent;
        lock(&self.shared).voices.push(Entry {
            id,
            path: req.path.clone(),
            device: key,
            rate,
            duration_s: end_frame as f64 / rate as f64,
            looping: req.looping,
            mirror,
            seeks_sent: 0,
            seq,
            announced: false,
            faded_at: None,
        });
        Ok(()) // VoiceStarted follows once the callback adopts the voice (see `announce`)
    }

    /// The open is outstanding (or stuck) for this device.
    fn blocked(&self, key: &str) -> bool {
        self.abandoned.values().any(|k| matches!(k, JobKind::Open(n) | JobKind::Close(n) if n == key))
    }

    /// Starts opening `key` on a helper thread; plays queue in its `Opening` slot meanwhile.
    fn start_open(&mut self, key: &str) -> Result<(), String> {
        if self.blocked(key) {
            return Err(NOT_RESPONDING.into());
        }
        let (factory, master, frames, k, shared) = (self.factory.clone(), self.master.clone(), self.settings.buffer_frames, key.to_string(), self.shared.clone());
        let job = move |progress: &dyn Fn()| {
            let idle = || lock(&shared).voices.is_empty();
            JobMsg::Opened(open_with_recovery(&*factory, &k, frames, &master, &idle, progress))
        };
        if !self.spawn_job(JobKind::Open(key.into()), job) {
            return Err("cannot start an audio thread".into());
        }
        self.devices.insert(key.into(), Slot::Opening(Vec::new()));
        Ok(())
    }

    fn spawn_job(&mut self, kind: JobKind, work: impl FnOnce(&dyn Fn()) -> JobMsg + Send + 'static) -> bool {
        let id = self.next_job;
        self.next_job += 1;
        let tx = self.job_tx.clone();
        let spawned = thread::Builder::new().name("padvibe-audio-call".into()).spawn(move || {
            let progress = || {
                let _ = tx.send((id, JobMsg::Progress));
            };
            let msg = catch_unwind(AssertUnwindSafe(|| work(&progress))).unwrap_or(JobMsg::Panicked);
            let _ = tx.send((id, msg));
        });
        if let Err(e) = spawned {
            tracing::error!(error = %e, ?kind, "cannot spawn an audio helper thread");
            return false;
        }
        self.jobs.insert(id, Job { kind, deadline: Instant::now() + self.settings.open_deadline });
        true
    }

    fn spawn_list(&mut self) {
        let busy = self.jobs.values().map(|j| &j.kind).chain(self.abandoned.values()).any(|k| matches!(k, JobKind::List));
        if !busy {
            let f = self.factory.clone();
            self.spawn_job(JobKind::List, move |_| JobMsg::Listed(f.list()));
        }
    }

    fn job_done(&mut self, id: u64, msg: JobMsg) {
        if matches!(msg, JobMsg::Progress) {
            if let Some(j) = self.jobs.get_mut(&id) {
                j.deadline = Instant::now() + self.settings.open_deadline;
            }
            return;
        }
        let Some(job) = self.jobs.remove(&id) else {
            // A call we gave up on came back at last: its device may be tried again.
            if let Some(kind) = self.abandoned.remove(&id) {
                tracing::warn!(?kind, "a stuck audio call returned");
                if let (JobKind::Open(key), JobMsg::Opened(Ok(dev))) = (kind, msg) {
                    self.close_device(key, dev);
                }
            }
            return;
        };
        match (job.kind, msg) {
            (JobKind::Open(key), JobMsg::Opened(res)) => self.opened(key, res),
            (JobKind::Open(key), _) => self.opened(key, Err("cannot open output device".into())),
            (JobKind::List, JobMsg::Listed(list)) => self.listed(list),
            _ => {}
        }
    }

    fn opened(&mut self, key: String, res: Result<Device, String>) {
        let plays = match self.devices.remove(&key) {
            Some(Slot::Opening(plays)) => plays,
            _ => Vec::new(),
        };
        match res {
            Ok(dev) => {
                tracing::info!(device = %key, actual = %dev.sink.name(), rate = dev.rate, channels = dev.sink.channels(), "output device open");
                lock(&self.shared).levels.push(dev.levels.clone());
                self.devices.insert(key, Slot::Open(dev));
                self.retain_rates();
                for (id, req) in plays {
                    self.try_play(id, req);
                }
            }
            Err(reason) => {
                tracing::error!(device = %key, %reason, "cannot open output device");
                for (_, req) in plays {
                    self.emit(EngineEvent::PlayFailed { path: req.path, reason: reason.clone() });
                }
            }
        }
    }

    fn listed(&mut self, raw: Vec<DeviceInfo>) {
        let list = number_devices(raw);
        let empty = list.is_empty();
        let changed = {
            let mut cur = self.shared.devices.lock().unwrap_or_else(|e| e.into_inner());
            let changed = *cur != list;
            *cur = list;
            changed
        };
        if changed && self.listed {
            self.emit(EngineEvent::DevicesChanged);
        }
        if empty && (changed || !self.listed) {
            tracing::error!("no audio output devices found");
            self.emit(EngineEvent::EngineError("no audio output devices found".into()));
        }
        self.listed = true;
        self.retry_fallbacks();
    }

    /// Closes fallback streams that carry no voices while the device they stand in for is listed;
    /// the next play (or `select_device`) then opens the real device. Playing voices finish where
    /// they are.
    fn retry_fallbacks(&mut self) {
        let listed: Vec<String> = self.shared.devices.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|d| d.name.clone()).collect();
        let busy: Vec<String> = lock(&self.shared).voices.iter().map(|e| e.device.clone()).collect();
        let back: Vec<String> = self
            .devices
            .iter()
            .filter(|(key, slot)| matches!(slot, Slot::Open(d) if d.fallback) && listed.contains(key) && !busy.contains(key))
            .map(|(key, _)| key.clone())
            .collect();
        for key in back {
            if let Some(Slot::Open(dev)) = self.devices.remove(&key) {
                tracing::info!(device = %key, "device is back; closing its fallback stream");
                self.close_device(key, dev);
            }
        }
    }

    /// Drops cached copies at rates no open device uses (after any open, close or rate change).
    fn retain_rates(&mut self) {
        let rates: Vec<u32> = self.devices.values().filter_map(|s| if let Slot::Open(d) = s { Some(d.rate) } else { None }).collect();
        self.cache.retain_rates(&rates);
        self.shared.cache_bytes.store(self.cache.total_bytes(), SeqCst);
    }

    /// Closes the stream on a helper thread: the render closure and its voices drop there.
    fn close_device(&mut self, key: String, dev: Device) {
        lock(&self.shared).levels.retain(|l| !Arc::ptr_eq(l, &dev.levels));
        self.spawn_job(JobKind::Close(key), move |_| {
            drop(dev);
            JobMsg::Closed
        });
        self.retain_rates();
    }

    /// The device failed or stalled: its voices are reported stopped and it is closed.
    fn kill(&mut self, key: &str, stalled: bool) {
        let Some(Slot::Open(dev)) = self.devices.remove(key) else { return };
        let shown = if key.is_empty() { "default" } else { key };
        tracing::error!(device = %shown, stalled, "output device gone; closing it");
        let reason = if stalled { NOT_RESPONDING } else { DEVICE_LOST };
        for mut e in self.take_where(|e| e.device == key) {
            if e.announced {
                e.faded_at = Some(e.faded_at.unwrap_or_else(|| e.position_s())); // never `ended`
                self.emit(e.finished_event());
            } else {
                self.emit(EngineEvent::PlayFailed { path: e.path, reason: reason.into() });
            }
        }
        self.close_device(key.to_string(), dev);
        if stalled {
            self.emit(EngineEvent::EngineError(format!("output device {shown} stopped responding")));
        }
        self.spawn_list(); // DevicesChanged follows if it is gone from the list
    }

    /// Plays still waiting for their device to open; `None` drops them all.
    fn drop_queued(&mut self, path: Option<&str>) {
        let mut gone = Vec::new();
        for slot in self.devices.values_mut() {
            if let Slot::Opening(plays) = slot {
                plays.retain(|(_, r)| {
                    let keep = path.is_some_and(|p| p != r.path);
                    if !keep {
                        gone.push(r.path.clone());
                    }
                    keep
                });
            }
        }
        for path in gone {
            self.emit(EngineEvent::PlayFailed { path, reason: STOPPED_BEFORE_START.into() });
        }
    }

    /// Applies a fader, loop, filter or seek change to plays of `path` still queued behind a
    /// device open, so the voice starts the way the caller last set it.
    fn patch_queued(&mut self, path: &str, change: impl Fn(&mut PlayRequest)) {
        for slot in self.devices.values_mut() {
            if let Slot::Opening(plays) = slot {
                plays.iter_mut().filter(|(_, r)| r.path == path).for_each(|(_, r)| change(r));
            }
        }
    }

    /// Sends one command per voice of `path`, built (and the entry updated) by `make`.
    fn for_path(&mut self, path: &str, mut make: impl FnMut(&mut Entry) -> AudioCmd) {
        let mut t = lock(&self.shared);
        for e in t.voices.iter_mut().filter(|e| e.path == path) {
            let cmd = make(e);
            if let Some(Slot::Open(d)) = self.devices.get_mut(&e.device) {
                d.send(cmd);
            }
        }
    }

    fn take_where(&mut self, pred: impl Fn(&Entry) -> bool) -> Vec<Entry> {
        let mut t = lock(&self.shared);
        if !t.voices.iter().any(&pred) {
            return Vec::new();
        }
        let (gone, keep) = std::mem::take(&mut t.voices).into_iter().partition(&pred);
        t.voices = keep;
        gone
    }

    /// Takes matching voices out of the table, tells their callbacks to hand them back, and
    /// emits `VoiceFinished` for each started one (`PlayFailed` for one not yet started).
    fn remove_where(&mut self, pred: impl Fn(&Entry) -> bool) {
        for e in self.take_where(pred) {
            if let Some(Slot::Open(d)) = self.devices.get_mut(&e.device) {
                d.send(AudioCmd::Remove(e.id));
            }
            if e.announced {
                self.emit(e.finished_event());
            } else {
                self.emit(EngineEvent::PlayFailed { path: e.path, reason: STOPPED_BEFORE_START.into() });
            }
        }
    }

    /// Emits `VoiceStarted`, in play order, for voices their device callback has adopted.
    fn announce(&mut self) {
        let mut t = lock(&self.shared);
        if t.voices.iter().all(|e| e.announced) {
            return;
        }
        // One reading per device: the callback may adopt more while we look.
        let adopted: HashMap<&str, u64> = self
            .devices
            .iter()
            .filter_map(|(k, s)| if let Slot::Open(d) = s { Some((k.as_str(), d.stats.adopted.load(Acquire))) } else { None })
            .collect();
        let mut started = Vec::new();
        for e in t.voices.iter_mut().filter(|e| !e.announced) {
            if adopted.get(e.device.as_str()).is_some_and(|n| *n >= e.seq) {
                e.announced = true;
                started.push(EngineEvent::VoiceStarted { voice: e.id, path: e.path.clone(), duration_s: e.duration_s });
            }
        }
        drop(t);
        for e in started {
            self.emit(e);
        }
    }

    /// Gives up on device calls past their deadline.
    fn expire_jobs(&mut self, now: Instant) {
        let late: Vec<u64> = self.jobs.iter().filter(|(_, j)| now > j.deadline).map(|(id, _)| *id).collect();
        for id in late {
            let Some(job) = self.jobs.remove(&id) else { continue };
            tracing::error!(kind = ?job.kind, deadline = ?self.settings.open_deadline, "audio device call is stuck; giving up on it");
            self.emit(EngineEvent::Wedged);
            if let JobKind::Open(key) = &job.kind {
                if let Some(Slot::Opening(plays)) = self.devices.remove(key) {
                    for (_, req) in plays {
                        self.emit(EngineEvent::PlayFailed { path: req.path, reason: NOT_RESPONDING.into() });
                    }
                }
            }
            self.abandoned.insert(id, job.kind);
        }
    }

    fn service(&mut self) {
        let now = Instant::now();
        self.shared.cache_bytes.store(self.cache.total_bytes(), SeqCst);
        let limit = self.settings.open_deadline;
        let mut gone = Vec::new();
        for (key, slot) in self.devices.iter_mut() {
            if let Slot::Open(d) = slot {
                d.service();
                if d.sink.failed() {
                    gone.push((key.clone(), false));
                } else if d.stalled(now, limit) {
                    gone.push((key.clone(), true));
                }
            }
        }
        for (key, stalled) in gone {
            self.kill(&key, stalled);
        }
        self.announce();
        if !self.shared.reaper_paused.load(SeqCst) {
            // Only voices already announced: one that ended before it was adopted still gets its
            // `VoiceStarted` first (a clip shorter than a block).
            self.remove_where(|e| e.announced && e.ended());
        }
        self.expire_jobs(now);
    }
}
