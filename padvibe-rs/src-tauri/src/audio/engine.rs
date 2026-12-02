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
//!
//! Decoding never runs on the engine thread: a play of an uncached file waits (`Decoding`) while a
//! small decode pool loads it, and the engine keeps servicing everything else meanwhile. A long
//! file starts at once from a stream instead and is cached in the background for its next play.
//! Plays of different uncached files decode in parallel, so they may start in any order.

use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, RecvTimeoutError, Sender};
use rtrb::{Consumer, Producer, PushError, RingBuffer};

use super::cache::{prepare, AudioCache, Loaded, Prepared, StreamInfo};
use super::decode::{probe_info, DecodeError};
use super::devices::number_devices;
use super::drift::{drift_ring, DriftReader, DriftWriter, DRIFT_TARGET_S};
use super::mixer::{finish_bus, mix_voices, route_into, BlockLevels, MixVoice, Smoothed, Source, VoiceMirror, VoiceParams};
use super::program::{InputBus, InputConfig, InputCtl, ProgramBus, ProgramCtl, Remote, PROGRAM_BLOCK};
use super::sink::{CaptureFn, DeviceInfo, InputStream, OutputSink, RenderFn, SinkError, SinkFactory};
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
/// Decode threads. One takes only plays, so a preload never delays a press.
const DECODE_THREADS: usize = 2;
/// An uncached file longer than this starts from a stream at once rather than waiting for its
/// decode (bounded latency whatever the length); it is cached in the background meanwhile.
const STREAM_FIRST_S: f64 = 5.0;
/// A failed open is retried once after this pause ("hardware not running" is often transient).
const OPEN_RETRY_DELAY: Duration = Duration::from_millis(200);
/// A busy driver is asked this often again (the stream holding it may still be closing).
const BUSY_RETRIES: usize = 10;
/// Frames each cross-device ring (input or other output into Program) holds.
const RING_FRAMES: usize = 32768;
/// Marks a cue companion's voice id: a copy of a voice on the cue device. Companions emit no
/// events and are not in the snapshot; they follow their path's stop, seek, loop, filter and fade.
const CUE_BIT: u64 = 1 << 62;

fn is_cue(id: u64) -> bool {
    id & CUE_BIT != 0
}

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
    /// Also sends the voice to the Program bus, at `program_gain` (linear gain in `[0, 1]`,
    /// independent of `volume`, after the fades). Music: talkover ducks it.
    pub to_program: bool,
    pub program_gain: f32,
    /// Also plays a copy on the cue (headphone) device, pre-fader at unity, never to Program.
    pub cue: Option<CueRoute>,
}

/// Where cue copies play: an output device and optionally its channel list (as `output_channels`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CueRoute {
    pub device: String,
    pub channels: Option<Vec<u32>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EngineEvent {
    VoiceStarted { voice: u64, path: String, duration_s: f64 },
    /// `position_s` is the voice's cursor when it was removed (what a pause stores); `ended` is
    /// true when it played to the end of its source, false when it was stopped.
    VoiceFinished { voice: u64, path: String, position_s: f64, ended: bool },
    PlayFailed { path: String, reason: String },
    /// The play `voice` waits for its file to be decoded off the engine thread; `VoiceStarted` or
    /// `PlayFailed` follows once it is (or the play is dropped by a stop first).
    Decoding { voice: u64, path: String },
    /// The decode `voice` waited for is done and the voice goes to its device now.
    Decoded { voice: u64, path: String },
    DevicesChanged,
    EngineError(String),
    Wedged,
    /// A new Program tap is ready (the main device opened or changed): take it with `program_tap`.
    /// Sent only after the first `program_tap` call.
    ProgramTapReady { rate: u32 },
    /// An output device opened at `rate` Hz (shown in Diagnostics).
    OutputRate(u32),
    /// A live input's device opened (`ok`) or is missing or lost ("No signal").
    InputStatus { id: u64, ok: bool },
    /// A route failed for a reason the user must be told (a second ASIO driver).
    Notice(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputInfo {
    pub id: u64,
    /// L/R peaks before the fader.
    pub level: [f32; 2],
    pub ok: bool,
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
    /// Program L/R peaks after its limiter.
    pub program_peak: [f32; 2],
    pub inputs: Vec<InputInfo>,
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
    /// Asked of output devices; None (and devices without it): the device's default rate.
    pub sample_rate: Option<u32>,
    /// Longest a device call (open, close, enumerate) may take, and longest a device with work may
    /// go without running its callback, before it is given up on (`Wedged`, voices stopped).
    pub open_deadline: Duration,
}

impl Default for EngineSettings {
    fn default() -> Self {
        EngineSettings { buffer_frames: 256, sample_rate: None, open_deadline: Duration::from_secs(5) }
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
    /// The main output's channel pair and the booth output.
    Outputs(Option<[u32; 2]>, Option<CueRoute>),
    Refresh,
    ProgramSend(String, bool, f32),
    Cue(String, Option<CueRoute>),
    SetInput(InputConfig),
    RemoveInput(u64),
    WantProgram,
    WantRecord,
    Preload(Vec<String>),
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
    Program(u64, f32),
    /// Makes this device the main one (Some) or not (None); the old bus is handed back.
    SetBus(Option<ProgramBus>),
    /// Where a non-main device's Program sends go; the old writer is handed back.
    SetSend(Option<DriftWriter>),
    AddRemote(Remote),
    RemoveRemote(u64),
    AddInput(InputBus),
    RemoveInput(u64),
    /// Moves a voice to other channels; the old list is handed back.
    Route(u64, Option<Vec<u32>>),
    /// Where the main bus puts monitored inputs.
    MonitorPair(Option<[u32; 2]>),
    /// Copies this (main) device's mix to the booth; the old tap is handed back.
    BoothTap(Option<BoothTap>),
    /// Plays the booth copy coming from the main device; the old feed is handed back.
    BoothFeed(Option<BoothFeed>),
}

/// The booth copy of the main pair, taken after the master gain and limiter.
struct BoothTap {
    from: [u32; 2],
    to: BoothTo,
}

enum BoothTo {
    /// Other channels of the same stream.
    Channels([u32; 2]),
    /// Another device, on its own clock.
    Device(DriftWriter),
}

impl BoothTap {
    /// No allocation.
    fn copy(&mut self, out: &mut [f32], channels: usize) {
        for frame in out.chunks_exact_mut(channels) {
            let l = frame.get(self.from[0] as usize).copied().unwrap_or(0.0);
            let r = frame.get(self.from[1] as usize).copied().unwrap_or(l);
            match &mut self.to {
                BoothTo::Channels(to) => route_into(&[l, r], frame, Some(&to[..])),
                BoothTo::Device(w) => {
                    w.push_frame(l, r);
                }
            }
        }
    }
}

struct BoothFeed {
    reader: DriftReader,
    to: [u32; 2],
    /// Stereo, `PROGRAM_BLOCK` frames.
    scratch: Vec<f32>,
}

impl BoothFeed {
    /// Adds into `out` (at most `PROGRAM_BLOCK` frames). No allocation.
    fn add(&mut self, out: &mut [f32], channels: usize) {
        let frames = out.len() / channels;
        self.reader.read(&mut self.scratch, frames);
        for (frame, s) in out.chunks_exact_mut(channels).zip(self.scratch.chunks_exact(2)) {
            route_into(s, frame, Some(&self.to[..]));
        }
    }
}

/// What a callback hands back to the engine thread to be freed there.
#[allow(dead_code)] // held only to be dropped on the engine thread
enum Garbage {
    Voice(MixVoice),
    Bus(ProgramBus),
    Send(DriftWriter),
    Remote(Remote),
    Input(InputBus),
    Route(Option<Vec<u32>>),
    Tap(BoothTap),
    Feed(BoothFeed),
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
    /// The request it was started with (a cue copy turned on later starts from it).
    req: PlayRequest,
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
    input_devices: Mutex<Vec<DeviceInfo>>,
    /// The newest Program tap, until `program_tap` takes it.
    tap: Mutex<Option<(Consumer<f32>, u32)>>,
    /// The newest record tap, until `record_tap` takes it.
    rec_tap: Mutex<Option<(Consumer<f32>, u32)>>,
    inputs: Mutex<Vec<(u64, Arc<InputCtl>)>>,
    /// Test hook: decodes of these paths sleep this long first.
    slow_decodes: Mutex<HashMap<String, Duration>>,
}

fn lk<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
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
    program: Arc<ProgramCtl>,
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
        let program = Arc::new(ProgramCtl::default());
        // Shutdown waits up to one deadline for device closes; allow for that plus a slow step.
        let join_timeout = settings.open_deadline * 2;
        let (job_tx, job_rx) = unbounded();
        let (decode_hi, hi_rx) = unbounded();
        let (decode_lo, lo_rx) = unbounded();
        let (done_tx, decoded) = unbounded();
        for n in 0..DECODE_THREADS {
            let (hi, lo, done, shared) = (hi_rx.clone(), (n > 0).then(|| lo_rx.clone()), done_tx.clone(), shared.clone());
            thread::Builder::new()
                .name("padvibe-decode".into())
                .spawn(move || decode_worker(hi, lo, done, &shared))
                .map_err(EngineStartError)?;
        }
        let mut worker = Worker {
            factory,
            settings,
            cache: AudioCache::new(CACHE_BUDGET, STREAM_THRESHOLD),
            devices: HashMap::new(),
            shared: shared.clone(),
            master: master.clone(),
            program: program.clone(),
            bus_gen: 0,
            next_serial: 1,
            inputs: HashMap::new(),
            input_token: 0,
            want_program: false,
            events: ev_tx.clone(),
            selected: None,
            main_pair: None,
            booth: None,
            booth_wired: None,
            retired: HashSet::new(),
            jobs: HashMap::new(),
            abandoned: HashMap::new(),
            next_job: 0,
            job_tx,
            job_rx,
            listed: false,
            decode_hi,
            decode_lo,
            decoded,
            loading: HashMap::new(),
            waiting: Vec::new(),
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
                program,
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
            .filter(|e| e.announced && !is_cue(e.id))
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
        drop(t);
        let inputs = lk(&self.inner.shared.inputs).iter().map(|(id, c)| InputInfo { id: *id, level: c.level(), ok: c.ok() }).collect();
        EngineSnapshot { voices, levels, engine_dead: false, program_peak: self.inner.program.peaks(), inputs }
    }

    /// Program bus gain: linear GAIN clamped to 0..=1 (callers apply `taper::position_to_gain`),
    /// non-finite ignored; glides over 10 ms.
    pub fn set_program_volume(&self, gain: f32) {
        self.inner.program.set_volume(gain);
    }

    /// How far talkover ducks the music on Program, in dB, clamped to -30..=0 (default -12).
    pub fn set_duck_db(&self, db: f32) {
        self.inner.program.set_duck_db(db);
    }

    /// Opens (`on`) or closes the Program send of the path's voices (and of plays still queued),
    /// at linear `gain`; glides over 10 ms.
    pub fn set_program_send(&self, path: &str, on: bool, gain: f32) {
        self.send(Cmd::ProgramSend(path.into(), on, sane_volume(gain)));
    }

    /// Starts (Some) or stops (None) the cue copy of the path's voices; a new copy starts at the
    /// voice's current position.
    pub fn set_cue(&self, path: &str, cue: Option<CueRoute>) {
        self.send(Cmd::Cue(path.into(), cue));
    }

    /// Takes the newest Program tap: interleaved stereo f32 at the returned rate (the main
    /// device's), about 2 s deep. None when none is waiting; the engine then opens the main
    /// device if needed and `ProgramTapReady` follows. A tap ends (no more data) when the main
    /// device changes or is lost; `ProgramTapReady` then announces its replacement. When the
    /// reader falls behind, new frames are dropped and counted (`program_overruns`): the reader
    /// should discard its backlog when that count moves.
    pub fn program_tap(&self) -> Option<(Consumer<f32>, u32)> {
        let tap = lk(&self.inner.shared.tap).take();
        if tap.is_none() {
            self.send(Cmd::WantProgram);
        }
        tap
    }

    /// Takes the newest record tap: the same audio as `program_tap`, on a second ring, so a
    /// recording and a stream never share a reader. None when none is waiting.
    pub fn record_tap(&self) -> Option<(Consumer<f32>, u32)> {
        lk(&self.inner.shared.rec_tap).take()
    }

    /// Opens the main device if needed; `ProgramTapReady` follows when a record tap is (or
    /// becomes) available.
    pub fn want_record(&self) {
        self.send(Cmd::WantRecord);
    }

    /// Program frames dropped because the tap's reader was behind (never blocks the callback).
    pub fn program_overruns(&self) -> u64 {
        self.inner.program.overruns()
    }

    /// Adds or updates a live input (by `id`). Changing only fader, mute or flags applies at once;
    /// a new device or channel choice reopens its capture stream. `InputStatus` reports the open.
    pub fn set_input(&self, cfg: InputConfig) {
        self.send(Cmd::SetInput(cfg));
    }

    pub fn remove_input(&self, id: u64) {
        self.send(Cmd::RemoveInput(id));
    }

    /// Input (capture) devices from the last enumeration, numbered like `devices`.
    pub fn input_devices(&self) -> Vec<DeviceInfo> {
        lk(&self.inner.shared.input_devices).clone()
    }

    /// The output device for plays that name none (None: the system default). Voices already
    /// playing stay on their device; the new one is opened now so the next play starts at once.
    pub fn select_device(&self, name: Option<String>) {
        self.send(Cmd::Select(name));
    }

    /// `main_pair`: the channels plays that follow the main device (and monitored inputs) use,
    /// None for the first ones; playing voices move at once. `booth`: a copy of that pair, at the
    /// same level, to another device or channel pair (None: no booth). Program is not affected.
    pub fn set_outputs(&self, main_pair: Option<[u32; 2]>, booth: Option<CueRoute>) {
        self.send(Cmd::Outputs(main_pair, booth));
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

    /// Decodes these files in the background at low priority (deduplicated; never evicting
    /// cached audio, so it stops at the cache budget), at the main device's rate when it is open.
    pub fn preload(&self, paths: Vec<String>) {
        self.send(Cmd::Preload(paths));
    }

    /// Test hook: every decode of `path` first sleeps `delay`.
    #[doc(hidden)]
    pub fn slow_decode(&self, path: &str, delay: Duration) {
        lk(&self.inner.shared.slow_decodes).insert(path.into(), delay);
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
    returned: Consumer<Garbage>,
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
    /// Identifies this stream's Program ring at the main device.
    serial: u64,
    /// Its callback holds the Program bus (it is the main device).
    has_bus: bool,
    /// The bus generation its Program sends are wired to (0: none).
    wired: u64,
    /// Its callback holds a booth tap / feed.
    booth_tap: bool,
    booth_feed: bool,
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
        while let Ok(g) = self.returned.pop() {
            if matches!(g, Garbage::Voice(_)) {
                self.in_flight -= 1;
            }
            drop(g); // freed here, on the engine thread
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
fn open_device(factory: &dyn SinkFactory, name: &str, buffer_frames: u32, want_channels: Option<u16>, sample_rate: Option<u32>, master: &Arc<AtomicU32>) -> Result<Device, SinkError> {
    let (cmds, cmd_rx) = RingBuffer::new(CMD_QUEUE);
    let (ret_tx, returned) = RingBuffer::new(MAX_VOICES + 64);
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
        prog: vec![0.0; PROGRAM_BLOCK * 2],
        bus: None,
        sends: None,
        tap: None,
        feed: None,
    };
    let f: RenderFn = Box::new(move |out| render.run(out));
    let sink = factory.open(name, buffer_frames, want_channels, sample_rate, f)?;
    let (rate, ch) = (sink.sample_rate(), sink.channels());
    if rate == 0 || ch == 0 {
        return Err(SinkError::Open(format!("device reports {rate} Hz, {ch} channels")));
    }
    rate_cell.store(rate, Relaxed); // before `channels`, whose Release publishes it
    channels.store(ch as usize, Release);
    let beat_seen = (0, Instant::now());
    Ok(Device { sink, rate, cmds, pending: VecDeque::new(), returned, in_flight: 0, levels, stats, adds_sent: 0, beat_seen, fallback: false, serial: 0, has_bus: false, wired: 0, booth_tap: false, booth_feed: false })
}

/// Opens `key` ("" is the system default) the way the old engine recovered from PaMacCore -9986:
/// retry once after 200 ms; then, if nothing plays anywhere, rebuild the host and look the name up
/// again; finally (when `fall_back`) fall back to the default device with 2 channels (the returned
/// device is then marked `fallback`). A busy driver is only waited for: never another device.
/// Runs on a helper thread; `idle` is asked at the moment of failure, and `progress` restarts the
/// engine's deadline before each new attempt.
#[allow(clippy::too_many_arguments)]
fn open_with_recovery(
    factory: &dyn SinkFactory,
    key: &str,
    buffer_frames: u32,
    sample_rate: Option<u32>,
    fall_back: bool,
    master: &Arc<AtomicU32>,
    idle: &dyn Fn() -> bool,
    progress: &dyn Fn(),
) -> Result<Device, SinkError> {
    let none = || SinkError::Open("no audio output device".into());
    let name = if key.is_empty() { factory.default_name().ok_or_else(none)? } else { key.to_string() };
    let open = |name: &str, channels: Option<u16>| {
        // A device that refuses the asked rate still opens at its own.
        open_device(factory, name, buffer_frames, channels, sample_rate, master)
            .or_else(|e| match sample_rate {
                Some(_) if !matches!(e, SinkError::Busy(_)) => open_device(factory, name, buffer_frames, channels, None, master),
                _ => Err(e),
            })
            .inspect_err(|e| tracing::warn!(device = name, error = %e, "cannot open output device"))
    };
    let mut first = open(&name, None);
    for _ in 0..BUSY_RETRIES {
        if !matches!(first, Err(SinkError::Busy(_))) {
            break;
        }
        thread::sleep(OPEN_RETRY_DELAY);
        progress();
        first = open(&name, None);
    }
    match first {
        Ok(d) => return Ok(d),
        Err(e @ SinkError::Busy(_)) => return Err(e),
        Err(_) => {}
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
    if !fall_back {
        return Err(SinkError::Open(format!("cannot open {name}")));
    }
    progress();
    let fallback = factory.default_name().ok_or_else(none)?;
    tracing::warn!(device = %name, %fallback, "falling back to the default output device with 2 channels");
    open(&fallback, Some(2))
        .map(|mut d| {
            d.fallback = fallback != name;
            d
        })
        .map_err(|e| match e {
            SinkError::Busy(m) => SinkError::Busy(m),
            e => SinkError::Open(format!("cannot open output device: {e}")),
        })
}

/// State owned by one device callback. `run` must not allocate, free, lock, log or block.
struct Render {
    cmds: Consumer<AudioCmd>,
    returned: Producer<Garbage>,
    voices: Vec<MixVoice>,
    master: Arc<AtomicU32>,
    /// This bus's smoothed master gain; rebuilt at the device rate on the first block.
    master_gain: Smoothed,
    master_rate: u32,
    rate: Arc<AtomicU32>,
    levels: Arc<Levels>,
    channels: Arc<AtomicUsize>,
    stats: Arc<CallbackStats>,
    /// This block's voice sends to Program (stereo, `PROGRAM_BLOCK` frames).
    prog: Vec<f32>,
    /// The main device renders Program here.
    bus: Option<ProgramBus>,
    /// Another device sends its Program sends to the main device through this ring.
    sends: Option<DriftWriter>,
    /// The booth copy out of this (main) device, and into this one.
    tap: Option<BoothTap>,
    feed: Option<BoothFeed>,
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
        if channels == 0 {
            out.fill(0.0);
            self.levels.store(BlockLevels::default());
            return;
        }
        let wants = self.bus.is_some() || self.sends.is_some();
        for chunk in out.chunks_mut(PROGRAM_BLOCK * channels) {
            let prog = &mut self.prog[..chunk.len() / channels * 2];
            mix_voices(&mut self.voices, chunk, channels, if wants { Some(&mut *prog) } else { None });
            if let Some(bus) = &mut self.bus {
                bus.process(prog, chunk, channels);
            } else if let Some(w) = &mut self.sends {
                w.write(prog);
            }
            // ponytail: levels of the last chunk; one chunk unless a block exceeds PROGRAM_BLOCK.
            self.levels.store(finish_bus(&mut self.master_gain, chunk, channels));
            // Booth last: it is the finished mix, and it never reaches Program or the meters.
            if let Some(tap) = &mut self.tap {
                tap.copy(chunk, channels);
            }
            if let Some(feed) = &mut self.feed {
                feed.add(chunk, channels);
            }
        }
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
                    self.give_back(Garbage::Voice(v));
                }
                self.stats.adopted.fetch_add(1, Release);
            }
            AudioCmd::Remove(id) => {
                if let Some(i) = self.voices.iter().position(|v| v.id == id) {
                    let v = self.voices.swap_remove(i);
                    self.give_back(Garbage::Voice(v));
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
            AudioCmd::Program(id, g) => {
                if let Some(v) = self.voice(id) {
                    v.program.set_target(g);
                }
            }
            AudioCmd::SetBus(bus) => {
                if let Some(old) = std::mem::replace(&mut self.bus, bus) {
                    self.give_back(Garbage::Bus(old));
                }
            }
            AudioCmd::SetSend(w) => {
                if let Some(old) = std::mem::replace(&mut self.sends, w) {
                    self.give_back(Garbage::Send(old));
                }
            }
            AudioCmd::AddRemote(r) => {
                let rejected = match &mut self.bus {
                    Some(b) => b.add_remote(r).err(),
                    None => Some(r),
                };
                if let Some(r) = rejected {
                    self.give_back(Garbage::Remote(r));
                }
            }
            AudioCmd::RemoveRemote(serial) => {
                if let Some(r) = self.bus.as_mut().and_then(|b| b.remove_remote(serial)) {
                    self.give_back(Garbage::Remote(r));
                }
            }
            AudioCmd::Route(id, channels) => {
                let old = match self.voice(id) {
                    Some(v) => std::mem::replace(&mut v.out_channels, channels),
                    None => channels,
                };
                self.give_back(Garbage::Route(old));
            }
            AudioCmd::MonitorPair(pair) => {
                if let Some(b) = &mut self.bus {
                    b.monitor_pair = pair;
                }
            }
            AudioCmd::BoothTap(tap) => {
                if let Some(old) = std::mem::replace(&mut self.tap, tap) {
                    self.give_back(Garbage::Tap(old));
                }
            }
            AudioCmd::BoothFeed(feed) => {
                if let Some(old) = std::mem::replace(&mut self.feed, feed) {
                    self.give_back(Garbage::Feed(old));
                }
            }
            AudioCmd::AddInput(i) => {
                let rejected = match &mut self.bus {
                    Some(b) => b.add_input(i).err(),
                    None => Some(i),
                };
                if let Some(i) = rejected {
                    self.give_back(Garbage::Input(i));
                }
            }
            AudioCmd::RemoveInput(id) => {
                if let Some(i) = self.bus.as_mut().and_then(|b| b.remove_input(id)) {
                    self.give_back(Garbage::Input(i));
                }
            }
        }
    }

    fn give_back(&mut self, v: Garbage) {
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
    OpenInput(u64),
    CloseInput,
}

enum JobMsg {
    /// The job started another attempt: its deadline restarts.
    Progress,
    Opened(Result<Device, SinkError>),
    Closed,
    Listed(Vec<DeviceInfo>, Vec<DeviceInfo>),
    /// (input id, open token, the stream, the ring's reader for the main device)
    InputOpened(u64, u64, Result<Box<dyn InputStream>, SinkError>, DriftReader),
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

/// A configured live input, seen from the engine thread.
struct InputSlot {
    cfg: InputConfig,
    ctl: Arc<InputCtl>,
    stream: Option<Box<dyn InputStream>>,
    /// The bus generation it is wired to (0: needs wiring).
    gen: u64,
    /// The latest open attempt; older results are closed unused.
    token: u64,
}

struct Worker {
    factory: Arc<dyn SinkFactory>,
    settings: EngineSettings,
    cache: AudioCache,
    // ponytail: devices stay open until they fail or the engine stops; idle-close when it matters.
    devices: HashMap<String, Slot>,
    shared: Arc<Shared>,
    master: Arc<AtomicU32>,
    program: Arc<ProgramCtl>,
    /// Bumped each time a Program bus is built (a main device opened or changed).
    bus_gen: u64,
    next_serial: u64,
    inputs: HashMap<u64, InputSlot>,
    input_token: u64,
    /// Someone asked for a tap: keep a main device open.
    want_program: bool,
    events: Sender<EngineEvent>,
    /// Device for plays that name none (None: the system default).
    selected: Option<String>,
    main_pair: Option<[u32; 2]>,
    booth: Option<CueRoute>,
    /// The booth copy as wired: (main serial, booth serial, from, to).
    booth_wired: Option<(u64, u64, [u32; 2], [u32; 2])>,
    /// Former main outputs, closed once nothing plays on them (releases an ASIO driver).
    retired: HashSet<String>,
    jobs: HashMap<u64, Job>,
    /// Jobs past their deadline. Their device stays unusable until the stuck call returns, so a
    /// wedged device never piles up threads.
    abandoned: HashMap<u64, JobKind>,
    next_job: u64,
    job_tx: Sender<(u64, JobMsg)>,
    job_rx: Receiver<(u64, JobMsg)>,
    /// The first enumeration has come back.
    listed: bool,
    /// Decode jobs for plays, and for preloads and background caching.
    decode_hi: Sender<DecodeJob>,
    decode_lo: Sender<DecodeJob>,
    decoded: Receiver<DecodeDone>,
    /// Loads in flight by (path, rate); true when on the play queue.
    loading: HashMap<(String, u32), bool>,
    /// Plays waiting for a load, in order: (voice, request, device rate).
    waiting: Vec<(u64, PlayRequest, u32)>,
}

/// A load for the decode pool. Rate 0: the file's own rate.
struct DecodeJob {
    path: String,
    rate: u32,
    /// The current cached decode, when only a resample is missing.
    base: Option<Arc<super::decode::Decoded>>,
    /// May push other audio out of the cache (false for a preload).
    evict: bool,
}

struct DecodeDone {
    path: String,
    rate: u32,
    evict: bool,
    result: Result<Prepared, DecodeError>,
}

/// A decode thread: plays first (`lo` is None for the play-only thread), until the engine goes.
fn decode_worker(hi: Receiver<DecodeJob>, lo: Option<Receiver<DecodeJob>>, done: Sender<DecodeDone>, shared: &Shared) {
    loop {
        let job = match &lo {
            Some(lo) => crossbeam_channel::select_biased! { recv(hi) -> j => j, recv(lo) -> j => j },
            None => hi.recv(),
        };
        let Ok(DecodeJob { path, rate, base, evict }) = job else { return };
        let delay = lk(&shared.slow_decodes).get(&path).copied(); // not held while sleeping
        if let Some(d) = delay {
            thread::sleep(d);
        }
        let result = catch_unwind(AssertUnwindSafe(|| prepare(Path::new(&path), rate, base, STREAM_THRESHOLD)))
            .unwrap_or_else(|_| Err(DecodeError::Corrupt("decoder panicked".into())));
        if done.send(DecodeDone { path, rate, evict, result }).is_err() {
            return;
        }
    }
}

impl Worker {
    fn run(&mut self, rx: Receiver<Cmd>) {
        let jobs = self.job_rx.clone();
        let decoded = self.decoded.clone();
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
                    recv(decoded) -> m => if let Ok(d) = m {
                        self.decode_done(d);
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
                for (id, req) in plays.drain(..) {
                    if !is_cue(id) {
                        let _ = self.events.send(EngineEvent::PlayFailed { path: req.path, reason: ENGINE_STOPPED.into() });
                    }
                }
            }
        }
        for (id, req, _) in std::mem::take(&mut self.waiting) {
            self.emit_for(id, EngineEvent::PlayFailed { path: req.path, reason: ENGINE_STOPPED.into() });
        }
        for e in self.take_where(|e| !e.announced) {
            self.emit_for(e.id, EngineEvent::PlayFailed { path: e.path, reason: ENGINE_STOPPED.into() });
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
        let streams: Vec<(u64, Box<dyn InputStream>)> = self.inputs.iter_mut().filter_map(|(id, s)| s.stream.take().map(|x| (*id, x))).collect();
        for (_, stream) in streams {
            self.close_input(stream);
        }
        let end = Instant::now() + self.settings.open_deadline;
        while self.jobs.values().any(|j| matches!(j.kind, JobKind::Close(_) | JobKind::CloseInput)) {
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
            } else if let JobMsg::InputOpened(_, _, Ok(stream), _) = msg {
                let _ = thread::Builder::new().name("padvibe-audio-close".into()).spawn(move || drop(stream));
            }
        }
    }

    fn emit(&self, e: EngineEvent) {
        // ponytail: unbounded; the controller drains it. Bound it if a stuck reader ever matters.
        let _ = self.events.send(e);
    }

    /// Emits a voice's event unless it is a cue companion (those are silent).
    fn emit_for(&self, id: u64, e: EngineEvent) {
        if !is_cue(id) {
            self.emit(e);
        }
    }

    fn main_key(&self) -> String {
        self.selected.clone().unwrap_or_default()
    }

    /// The stream a device name goes to ("" is the system default). A name that is the main
    /// device's own gets the main stream: one device never opens twice.
    fn key_for(&self, name: Option<&str>) -> String {
        let main = self.main_key();
        let Some(name) = name.filter(|n| *n != main) else { return main };
        let is_main = match self.devices.get(&main) {
            Some(Slot::Open(d)) => d.sink.name() == name,
            Some(Slot::Opening(_)) => main.is_empty() && lk(&self.shared.devices).iter().any(|d| d.is_default && d.name == name),
            None => false,
        };
        if is_main {
            main
        } else {
            name.to_string()
        }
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
                self.loading.retain(|(p, _), _| *p != path); // a load still running is not cached
                self.cache.evict(Path::new(&path));
            }
            Cmd::Preload(paths) => {
                let rate = match self.devices.get(&self.main_key()) {
                    Some(Slot::Open(d)) => d.rate,
                    _ => 0,
                };
                for path in paths {
                    if !self.cache.has_room() {
                        break;
                    }
                    if !self.cache.cached(Path::new(&path), rate) {
                        self.load(&path, rate, false, false);
                    }
                }
            }
            // Plays still waiting for their device take the change too (`patch_queued`).
            Cmd::Seek(path, secs) => {
                // NaN and negatives go to 0; huge values saturate and the source clamps them.
                self.patch_queued(&path, |_, r| r.start_seconds = secs.max(0.0));
                self.for_path(&path, |e| {
                    e.seeks_sent += 1;
                    AudioCmd::Seek(e.id, (secs.max(0.0) * e.rate as f64) as usize)
                });
            }
            Cmd::Looping(path, on) => {
                self.patch_queued(&path, |_, r| r.looping = on);
                self.for_path(&path, |e| {
                    e.looping = on;
                    AudioCmd::Looping(e.id, on)
                });
            }
            Cmd::Volume(path, v) => {
                // Cue copies are pre-fader: they stay at unity.
                self.patch_queued(&path, |id, r| r.volume = if is_cue(id) { 1.0 } else { v });
                self.for_path(&path, |e| AudioCmd::Volume(e.id, if is_cue(e.id) { 1.0 } else { v }));
            }
            Cmd::Filter(path, kind, hz) => {
                self.patch_queued(&path, |_, r| (r.filter_type, r.filter_hz) = (kind, hz));
                self.for_path(&path, |e| AudioCmd::Filter(e.id, kind, hz, e.rate));
            }
            Cmd::Outputs(pair, booth) => {
                self.booth = booth;
                if pair != self.main_pair {
                    self.main_pair = pair;
                    self.apply_main_pair();
                }
                self.rewire();
            }
            Cmd::Select(name) => {
                let old = self.main_key();
                self.selected = name;
                if old != self.main_key() {
                    self.retired.insert(old);
                }
                let key = self.selected.clone().unwrap_or_default();
                self.retry_fallbacks(); // the device may be back; the list is refreshed below
                if !self.devices.contains_key(&key) {
                    if let Err(reason) = self.start_open(&key) {
                        tracing::warn!(device = %key, %reason, "cannot open the selected device");
                    }
                } else if matches!(self.devices.get(&key), Some(Slot::Open(d)) if d.fallback) {
                    self.spawn_list(); // still on a fallback: `listed` retries once the name shows up
                }
                self.rewire();
            }
            Cmd::Refresh => self.spawn_list(),
            Cmd::ProgramSend(path, on, gain) => {
                self.patch_queued(&path, |id, r| (r.to_program, r.program_gain) = (on && !is_cue(id), gain));
                let g = if on { gain } else { 0.0 };
                self.for_path(&path, |e| AudioCmd::Program(e.id, if is_cue(e.id) { 0.0 } else { g }));
            }
            Cmd::Cue(path, route) => {
                self.drop_queued_where(|id, r| is_cue(id) && r.path == path);
                self.remove_where(|e| is_cue(e.id) && e.path == path);
                self.patch_queued(&path, |id, r| {
                    if !is_cue(id) {
                        r.cue = route.clone();
                    }
                });
                if let Some(route) = route {
                    let mains: Vec<(u64, PlayRequest)> = lock(&self.shared)
                        .voices
                        .iter()
                        .filter(|e| e.path == path && !is_cue(e.id))
                        .map(|e| (e.id, PlayRequest { start_seconds: e.position_s(), fade_in_ms: 0, cue: Some(route.clone()), ..e.req.clone() }))
                        .collect();
                    for (id, req) in mains {
                        self.start_cue(id, &req);
                    }
                }
            }
            Cmd::SetInput(cfg) => {
                let id = cfg.id;
                let reopen = match self.inputs.get_mut(&id) {
                    Some(slot) => {
                        let moved = slot.cfg.device_name != cfg.device_name || slot.cfg.channels != cfg.channels;
                        slot.ctl.apply(&cfg);
                        slot.cfg = cfg;
                        moved
                    }
                    None => {
                        let ctl = Arc::new(InputCtl::default());
                        ctl.apply(&cfg);
                        lk(&self.shared.inputs).push((id, ctl.clone()));
                        self.inputs.insert(id, InputSlot { cfg, ctl, stream: None, gen: 0, token: 0 });
                        true
                    }
                };
                if reopen {
                    if let Some(slot) = self.inputs.get_mut(&id) {
                        slot.gen = 0;
                    }
                    self.rewire();
                }
            }
            Cmd::RemoveInput(id) => {
                let Some(mut slot) = self.inputs.remove(&id) else { return };
                lk(&self.shared.inputs).retain(|(i, _)| *i != id);
                let main = self.main_key();
                if let Some(Slot::Open(m)) = self.devices.get_mut(&main) {
                    m.send(AudioCmd::RemoveInput(id));
                }
                if let Some(stream) = slot.stream.take() {
                    self.close_input(stream);
                }
            }
            Cmd::WantProgram => {
                self.want_program = true;
                // A tap built before anyone asked was not announced.
                if let Some(rate) = lk(&self.shared.tap).as_ref().map(|t| t.1) {
                    self.emit(EngineEvent::ProgramTapReady { rate });
                }
                self.rewire();
            }
            Cmd::WantRecord => {
                self.want_program = true;
                if let Some(rate) = lk(&self.shared.rec_tap).as_ref().map(|t| t.1) {
                    self.emit(EngineEvent::ProgramTapReady { rate });
                }
                self.rewire();
            }
            Cmd::Quit => {}
            Cmd::Panic => panic!("injected test panic"),
        }
    }

    /// Moves what follows the main pair (voices and monitored inputs) onto it, live.
    fn apply_main_pair(&mut self) {
        let main = self.main_key();
        let pair = self.main_pair;
        let Some(Slot::Open(d)) = self.devices.get_mut(&main) else { return };
        d.send(AudioCmd::MonitorPair(pair));
        for e in lock(&self.shared).voices.iter().filter(|e| e.device == main) {
            if e.req.device_name.is_none() && e.req.output_channels.is_none() {
                d.send(AudioCmd::Route(e.id, pair.map(|p| p.to_vec())));
            }
        }
    }

    /// Connects the booth copy as chosen, opening its device when needed. A booth that cannot
    /// have its own device gets nothing (never another device's speakers).
    fn wire_booth(&mut self) {
        let main = self.main_key();
        let from = self.main_pair.unwrap_or([0, 1]);
        let mut want = None;
        if let Some(route) = self.booth.clone() {
            let key = self.key_for(Some(&route.device));
            let to = match route.channels.as_deref() {
                Some([a, b, ..]) => [*a, *b],
                _ => [0, 1],
            };
            let serial_of = |s: Option<&Slot>| match s {
                Some(Slot::Open(d)) if !d.fallback || d.has_bus => Some((d.serial, d.rate)),
                _ => None,
            };
            if !self.devices.contains_key(&key) && key != main {
                if let Err(reason) = self.start_open_as(&key, false) {
                    tracing::warn!(device = %key, %reason, "cannot open the booth device");
                }
            }
            let main_dev = match self.devices.get(&main) {
                Some(Slot::Open(d)) => Some((d.serial, d.rate)),
                _ => None,
            };
            let booth_dev = if key == main { main_dev } else { serial_of(self.devices.get(&key)) };
            if let (Some(m), Some(b)) = (main_dev, booth_dev) {
                // The main pair itself would only double the main output.
                if key != main || to != from {
                    want = Some((key, m, b, to));
                }
            }
        }
        let wired = want.as_ref().map(|(_, m, b, to)| (m.0, b.0, from, *to));
        if wired == self.booth_wired {
            return;
        }
        self.booth_wired = wired;
        for slot in self.devices.values_mut() {
            if let Slot::Open(d) = slot {
                if std::mem::take(&mut d.booth_tap) {
                    d.send(AudioCmd::BoothTap(None));
                }
                if std::mem::take(&mut d.booth_feed) {
                    d.send(AudioCmd::BoothFeed(None));
                }
            }
        }
        let Some((key, m, b, to)) = want else { return };
        let dest = if key == main {
            BoothTo::Channels(to)
        } else {
            let (w, mut reader) = drift_ring(RING_FRAMES);
            reader.set_rates(m.1, b.1, DRIFT_TARGET_S);
            if let Some(Slot::Open(d)) = self.devices.get_mut(&key) {
                d.send(AudioCmd::BoothFeed(Some(BoothFeed { reader, to, scratch: vec![0.0; PROGRAM_BLOCK * 2] })));
                d.booth_feed = true;
            }
            BoothTo::Device(w)
        };
        if let Some(Slot::Open(d)) = self.devices.get_mut(&main) {
            d.send(AudioCmd::BoothTap(Some(BoothTap { from, to: dest })));
            d.booth_tap = true;
        }
    }

    /// Closes former main outputs that nothing uses any more.
    fn close_retired(&mut self) {
        if self.retired.is_empty() {
            return;
        }
        let main = self.main_key();
        let booth = self.booth.as_ref().map(|r| self.key_for(Some(&r.device)));
        for key in self.retired.clone() {
            if key == main || Some(&key) == booth.as_ref() {
                self.retired.remove(&key);
                continue;
            }
            if matches!(self.devices.get(&key), Some(Slot::Opening(_))) || lock(&self.shared).voices.iter().any(|e| e.device == key) {
                continue;
            }
            self.retired.remove(&key);
            if let Some(Slot::Open(dev)) = self.devices.remove(&key) {
                self.close_device(key, dev);
            }
        }
    }

    fn try_play(&mut self, id: u64, req: PlayRequest) {
        self.try_start(id, req, None);
    }

    /// `try_play` with audio a load just finished (used when it is at the device's rate).
    fn try_start(&mut self, id: u64, req: PlayRequest, ready: Option<Loaded>) {
        let played = catch_unwind(AssertUnwindSafe(|| self.play(id, &req, ready)));
        let failure = match played {
            Ok(Ok(())) => None,
            Ok(Err(reason)) => Some(reason),
            Err(_) => Some("could not play this file".to_string()),
        };
        if let Some(reason) = failure {
            tracing::warn!(path = %req.path, %reason, cue = is_cue(id), "play failed");
            self.emit_for(id, EngineEvent::PlayFailed { path: req.path, reason });
        }
    }

    /// Starts the voice, or queues the play behind its device's open or its file's decode.
    fn play(&mut self, id: u64, req: &PlayRequest, ready: Option<Loaded>) -> Result<(), String> {
        let path = Path::new(&req.path);
        // A cheap check, so a missing file fails before opening a device; decoding comes later.
        std::fs::metadata(path).map_err(|e| decode_reason(&DecodeError::Io(e)).to_string())?;
        let key = self.key_for(req.device_name.as_deref());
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
        // Decoded and resampled once per path and rate off this thread, then shared by every voice.
        let ready = ready.filter(|l| matches!(l, Loaded::Stream(_)) || matches!(l, Loaded::Cached(d) if d.sample_rate == rate));
        let loaded = match ready.or_else(|| self.cache.lookup(path, rate)) {
            Some(l) => l,
            None => match self.stream_first(path) {
                Some(info) => {
                    self.load(&req.path, rate, true, false); // cached for the next play
                    Loaded::Stream(info)
                }
                None => {
                    self.load(&req.path, rate, true, true);
                    self.waiting.push((id, req.clone(), rate));
                    self.emit_for(id, EngineEvent::Decoding { voice: id, path: req.path.clone() });
                    return Ok(());
                }
            },
        };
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
            // Plays that name no device and no channels follow the main pair.
            out_channels: req.output_channels.clone().or_else(|| self.main_pair.filter(|_| req.device_name.is_none()).map(|p| p.to_vec())),
            filter_type: req.filter_type,
            filter_freq: req.filter_hz,
            fade_in_frames: ms_to_frames(req.fade_in_ms, rate),
            fade_out_frames: ms_to_frames(req.fade_out_ms, rate),
        };
        let mut voice = MixVoice::new(id, source, params, rate);
        if req.to_program && !is_cue(id) {
            voice.program = Smoothed::new(sane_volume(req.program_gain), rate);
        }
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
            req: req.clone(),
        });
        if !is_cue(id) && req.cue.is_some() {
            self.start_cue(id, req);
        }
        Ok(()) // VoiceStarted follows once the callback adopts the voice (see `announce`)
    }

    /// Stream info for an uncached file long enough to start from a stream (headers only).
    fn stream_first(&self, path: &Path) -> Option<StreamInfo> {
        let (channels, sample_rate, frames) = match self.cache.peek(path) {
            Some(d) => (d.channels, d.sample_rate, d.frames),
            None => match probe_info(path) {
                Ok((c, r, Some(f))) => (c, r, f),
                _ => return None, // unknown length (or unreadable): the decode decides
            },
        };
        (sample_rate > 0 && frames as f64 / sample_rate as f64 > STREAM_FIRST_S)
            .then(|| StreamInfo { path: path.to_path_buf(), channels, sample_rate, frames })
    }

    /// Queues a load of `path` at `rate` for the decode pool unless one is already queued there
    /// (a play still jumps a queued preload).
    fn load(&mut self, path: &str, rate: u32, evict: bool, play: bool) {
        let k = (path.to_string(), rate);
        if self.loading.get(&k).is_some_and(|hi| *hi || !play) {
            return;
        }
        let job = DecodeJob { path: path.into(), rate, base: self.cache.peek(Path::new(path)), evict };
        let q = if play { &self.decode_hi } else { &self.decode_lo };
        if q.send(job).is_ok() {
            self.loading.insert(k, play);
        }
    }

    /// A load finished: cache it and start (or fail) the plays waiting for it.
    fn decode_done(&mut self, d: DecodeDone) {
        if self.loading.remove(&(d.path.clone(), d.rate)).is_none() {
            return; // unloaded meanwhile (or a duplicate already served)
        }
        let (plays, rest) = std::mem::take(&mut self.waiting).into_iter().partition(|(_, r, rate)| r.path == d.path && *rate == d.rate);
        self.waiting = rest;
        let plays: Vec<(u64, PlayRequest, u32)> = plays;
        let loaded = match d.result {
            Ok(p) => self.cache.insert(p, d.evict || !plays.is_empty()),
            Err(e) => {
                tracing::debug!(path = %d.path, error = %e, "decode failed");
                for (id, req, _) in plays {
                    tracing::warn!(path = %req.path, reason = decode_reason(&e), cue = is_cue(id), "play failed");
                    self.emit_for(id, EngineEvent::PlayFailed { path: req.path, reason: decode_reason(&e).into() });
                }
                return;
            }
        };
        self.shared.resamples.store(self.cache.resample_count(), SeqCst);
        for (id, req, _) in plays {
            self.emit_for(id, EngineEvent::Decoded { voice: id, path: req.path.clone() });
            self.try_start(id, req, Some(loaded.clone()));
        }
    }

    /// Plays the cue copy of voice `id` (its request carries the route): pre-fader, no Program.
    fn start_cue(&mut self, id: u64, req: &PlayRequest) {
        let Some(route) = req.cue.clone() else { return };
        let copy = PlayRequest {
            device_name: Some(route.device),
            output_channels: route.channels,
            volume: 1.0,
            to_program: false,
            program_gain: 0.0,
            cue: None,
            ..req.clone()
        };
        self.try_play(id | CUE_BIT, copy);
    }

    /// The open is outstanding (or stuck) for this device.
    fn blocked(&self, key: &str) -> bool {
        self.abandoned.values().any(|k| matches!(k, JobKind::Open(n) | JobKind::Close(n) if n == key))
    }

    /// Starts opening `key` on a helper thread; plays queue in its `Opening` slot meanwhile.
    fn start_open(&mut self, key: &str) -> Result<(), String> {
        self.start_open_as(key, true)
    }

    fn start_open_as(&mut self, key: &str, fall_back: bool) -> Result<(), String> {
        if self.blocked(key) {
            return Err(NOT_RESPONDING.into());
        }
        let (factory, master, frames, k, shared) = (self.factory.clone(), self.master.clone(), self.settings.buffer_frames, key.to_string(), self.shared.clone());
        let rate = self.settings.sample_rate;
        let job = move |progress: &dyn Fn()| {
            let idle = || lock(&shared).voices.is_empty();
            JobMsg::Opened(open_with_recovery(&*factory, &k, frames, rate, fall_back, &master, &idle, progress))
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
            self.spawn_job(JobKind::List, move |_| JobMsg::Listed(f.list(), f.list_inputs()));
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
                match (kind, msg) {
                    (JobKind::Open(key), JobMsg::Opened(Ok(dev))) => self.close_device(key, dev),
                    (_, JobMsg::InputOpened(_, _, Ok(stream), _)) => self.close_input(stream),
                    _ => {}
                }
            }
            return;
        };
        match (job.kind, msg) {
            (JobKind::Open(key), JobMsg::Opened(res)) => self.opened(key, res),
            (JobKind::Open(key), _) => self.opened(key, Err(SinkError::Open("cannot open output device".into()))),
            (JobKind::List, JobMsg::Listed(list, inputs)) => self.listed(list, inputs),
            (_, JobMsg::InputOpened(input, token, res, reader)) => self.input_opened(input, token, res, reader),
            (JobKind::OpenInput(input), _) => self.input_failed(input, "cannot open input device"),
            _ => {}
        }
    }

    fn opened(&mut self, key: String, res: Result<Device, SinkError>) {
        let plays = match self.devices.remove(&key) {
            Some(Slot::Opening(plays)) => plays,
            _ => Vec::new(),
        };
        match res {
            Ok(mut dev) => {
                tracing::info!(device = %key, actual = %dev.sink.name(), rate = dev.rate, channels = dev.sink.channels(), "output device open");
                lock(&self.shared).levels.push(dev.levels.clone());
                dev.serial = self.next_serial;
                self.next_serial += 1;
                self.devices.insert(key, Slot::Open(dev));
                self.retain_rates();
                self.rewire();
                for (id, req) in plays {
                    self.try_play(id, req);
                }
            }
            Err(e) => {
                let reason = e.to_string();
                tracing::error!(device = %key, %reason, "cannot open output device");
                if matches!(e, SinkError::Busy(_)) {
                    self.emit(EngineEvent::Notice(reason.clone()));
                }
                let off_main = matches!(e, SinkError::Busy(_)) && key != self.main_key();
                for (id, req) in plays {
                    if off_main && req.to_program && !is_cue(id) {
                        // An output choice never takes a sound off air: it plays on the main
                        // stream into Program only (no channels, so no speakers).
                        self.try_play(id, PlayRequest { device_name: None, output_channels: Some(Vec::new()), ..req });
                    } else {
                        self.emit_for(id, EngineEvent::PlayFailed { path: req.path, reason: reason.clone() });
                    }
                }
            }
        }
    }

    fn listed(&mut self, raw: Vec<DeviceInfo>, raw_inputs: Vec<DeviceInfo>) {
        let list = number_devices(raw);
        let empty = list.is_empty();
        let changed = {
            let mut cur = self.shared.devices.lock().unwrap_or_else(|e| e.into_inner());
            let changed = *cur != list;
            *cur = list;
            changed
        };
        let inputs = number_devices(raw_inputs);
        let changed = {
            let mut cur = lk(&self.shared.input_devices);
            let changed_in = *cur != inputs;
            *cur = inputs;
            changed || changed_in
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
        // "No signal" inputs reconnect on a refresh (not those still opening).
        let opening: Vec<u64> = self.jobs.values().filter_map(|j| if let JobKind::OpenInput(id) = j.kind { Some(id) } else { None }).collect();
        for (id, slot) in self.inputs.iter_mut() {
            if slot.stream.is_none() && !slot.ctl.ok() && !opening.contains(id) {
                slot.gen = 0;
            }
        }
        self.rewire();
    }

    /// Wires Program to the main device (the one plays without a device go to): builds its bus
    /// when it has none (a new tap, `ProgramTapReady`), demotes a previous main, connects every
    /// other open device's sends through a drift ring, and (re)opens inputs not wired to the
    /// current bus. Opens the main device when inputs or a tap need it.
    fn rewire(&mut self) {
        let main = self.main_key();
        for (key, slot) in self.devices.iter_mut() {
            if let Slot::Open(d) = slot {
                if d.has_bus && *key != main {
                    d.send(AudioCmd::SetBus(None));
                    (d.has_bus, d.wired) = (false, 0);
                }
            }
        }
        let mut new_tap = None;
        let main_rate = match self.devices.get_mut(&main) {
            Some(Slot::Open(m)) => {
                if !m.has_bus {
                    self.bus_gen += 1;
                    let (mut bus, tap) = ProgramBus::new(m.rate, self.program.clone());
                    bus.monitor_pair = self.main_pair;
                    *lk(&self.shared.rec_tap) = Some((bus.record_tap(m.rate), m.rate));
                    let _ = self.events.send(EngineEvent::OutputRate(m.rate));
                    m.send(AudioCmd::SetSend(None));
                    m.send(AudioCmd::SetBus(Some(bus)));
                    (m.has_bus, m.wired) = (true, self.bus_gen);
                    *lk(&self.shared.tap) = Some((tap, m.rate));
                    new_tap = Some(m.rate);
                }
                m.rate
            }
            Some(Slot::Opening(_)) => return,
            None => {
                if self.want_program || !self.inputs.is_empty() {
                    if let Err(reason) = self.start_open(&main) {
                        tracing::warn!(device = %main, %reason, "cannot open the main device for Program");
                    }
                }
                return;
            }
        };
        // Announced only once someone asked for a tap (`program_tap`), so other listeners see no noise.
        if let Some(rate) = new_tap.filter(|_| self.want_program) {
            self.emit(EngineEvent::ProgramTapReady { rate });
        }
        let gen = self.bus_gen;
        let mut remotes = Vec::new();
        for (key, slot) in self.devices.iter_mut() {
            if let Slot::Open(d) = slot {
                if *key != main && d.wired != gen {
                    let (w, mut reader) = drift_ring(RING_FRAMES);
                    reader.set_rates(d.rate, main_rate, DRIFT_TARGET_S);
                    d.send(AudioCmd::SetSend(Some(w)));
                    d.wired = gen;
                    remotes.push(Remote { serial: d.serial, reader });
                }
            }
        }
        if let Some(Slot::Open(m)) = self.devices.get_mut(&main) {
            for r in remotes {
                m.send(AudioCmd::AddRemote(r));
            }
        }
        self.wire_booth();
        let stale: Vec<u64> = self.inputs.iter().filter(|(_, s)| s.gen != gen).map(|(id, _)| *id).collect();
        for id in stale {
            self.wire_input(id, main_rate);
        }
    }

    /// (Re)opens an input's capture stream on a helper thread, with a fresh ring to the main bus.
    fn wire_input(&mut self, id: u64, main_rate: u32) {
        let main = self.main_key();
        if let Some(Slot::Open(m)) = self.devices.get_mut(&main) {
            m.send(AudioCmd::RemoveInput(id));
        }
        let (gen, token) = (self.bus_gen, self.input_token + 1);
        self.input_token = token;
        let Some(slot) = self.inputs.get_mut(&id) else { return };
        (slot.gen, slot.token) = (gen, token);
        let old = slot.stream.take();
        let (name, (a, b)) = (slot.cfg.device_name.clone(), slot.cfg.channels);
        if let Some(stream) = old {
            self.close_input(stream);
        }
        let (mut w, mut reader) = drift_ring(RING_FRAMES);
        reader.set_rates(main_rate, main_rate, DRIFT_TARGET_S); // the input's rate is set once open
        let capture: CaptureFn = Box::new(move |data: &[f32], ch: usize| {
            if ch == 0 {
                return;
            }
            for frame in data.chunks_exact(ch) {
                let l = frame.get(a as usize).copied().unwrap_or(0.0);
                let r = b.map_or(l, |b| frame.get(b as usize).copied().unwrap_or(0.0));
                w.push_frame(l, r);
            }
        });
        let f = self.factory.clone();
        let job = move |_: &dyn Fn()| JobMsg::InputOpened(id, token, f.open_input(&name, capture), reader);
        if !self.spawn_job(JobKind::OpenInput(id), job) {
            self.input_failed(id, "cannot start an audio thread");
        }
    }

    fn input_opened(&mut self, id: u64, token: u64, res: Result<Box<dyn InputStream>, SinkError>, mut reader: DriftReader) {
        let current = self.inputs.get(&id).is_some_and(|s| s.token == token && s.gen == self.bus_gen);
        let stream = match res {
            Ok(stream) => stream,
            Err(e) => {
                if current {
                    if matches!(e, SinkError::Busy(_)) {
                        self.emit(EngineEvent::Notice(e.to_string()));
                    }
                    self.input_failed(id, &e.to_string());
                }
                return;
            }
        };
        let main = self.main_key();
        let main_dev = match self.devices.get_mut(&main) {
            Some(Slot::Open(m)) if m.has_bus && current => m,
            _ => return self.close_input(stream), // superseded meanwhile
        };
        let Some(slot) = self.inputs.get_mut(&id) else { return };
        reader.set_rates(stream.sample_rate(), main_dev.rate, DRIFT_TARGET_S);
        tracing::info!(input = id, device = %slot.cfg.device_name, rate = stream.sample_rate(), channels = stream.channels(), "input device open");
        main_dev.send(AudioCmd::AddInput(InputBus::new(id, reader, slot.ctl.clone(), main_dev.rate)));
        slot.stream = Some(stream);
        slot.ctl.set_ok(true);
        self.emit(EngineEvent::InputStatus { id, ok: true });
    }

    /// The input shows "No signal" until a refresh (or a new device choice) reopens it.
    fn input_failed(&mut self, id: u64, reason: &str) {
        let Some(slot) = self.inputs.get_mut(&id) else { return };
        tracing::warn!(input = id, device = %slot.cfg.device_name, %reason, "input device unavailable");
        slot.ctl.set_ok(false);
        let stream = slot.stream.take();
        let main = self.main_key();
        if let Some(Slot::Open(m)) = self.devices.get_mut(&main) {
            m.send(AudioCmd::RemoveInput(id));
        }
        if let Some(stream) = stream {
            self.close_input(stream);
        }
        self.emit(EngineEvent::InputStatus { id, ok: false });
    }

    fn close_input(&mut self, stream: Box<dyn InputStream>) {
        self.spawn_job(JobKind::CloseInput, move |_| {
            drop(stream);
            JobMsg::Closed
        });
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
        if !dev.has_bus {
            let main = self.main_key();
            if let Some(Slot::Open(m)) = self.devices.get_mut(&main) {
                m.send(AudioCmd::RemoveRemote(dev.serial));
            }
        }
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
            let id = e.id;
            if e.announced {
                e.faded_at = Some(e.faded_at.unwrap_or_else(|| e.position_s())); // never `ended`
                self.emit_for(id, e.finished_event());
            } else {
                self.emit_for(id, EngineEvent::PlayFailed { path: e.path, reason: reason.into() });
            }
        }
        self.close_device(key.to_string(), dev);
        if stalled {
            self.emit(EngineEvent::EngineError(format!("output device {shown} stopped responding")));
        }
        self.spawn_list(); // DevicesChanged follows if it is gone from the list
        self.rewire();
    }

    /// Plays still waiting for their device to open or their decode; `None` drops them all.
    fn drop_queued(&mut self, path: Option<&str>) {
        self.drop_queued_where(|_, r| path.is_none_or(|p| p == r.path));
    }

    fn drop_queued_where(&mut self, pred: impl Fn(u64, &PlayRequest) -> bool) {
        let mut gone = Vec::new();
        self.waiting.retain(|(id, r, _)| {
            let keep = !pred(*id, r);
            if !keep {
                gone.push((*id, r.path.clone()));
            }
            keep
        });
        for slot in self.devices.values_mut() {
            if let Slot::Opening(plays) = slot {
                plays.retain(|(id, r)| {
                    let keep = !pred(*id, r);
                    if !keep {
                        gone.push((*id, r.path.clone()));
                    }
                    keep
                });
            }
        }
        for (id, path) in gone {
            self.emit_for(id, EngineEvent::PlayFailed { path, reason: STOPPED_BEFORE_START.into() });
        }
    }

    /// Applies a fader, loop, filter or seek change to plays of `path` still queued behind a
    /// device open or a decode, so the voice starts the way the caller last set it.
    fn patch_queued(&mut self, path: &str, change: impl Fn(u64, &mut PlayRequest)) {
        self.waiting.iter_mut().filter(|(_, r, _)| r.path == path).for_each(|(id, r, _)| change(*id, r));
        for slot in self.devices.values_mut() {
            if let Slot::Opening(plays) = slot {
                plays.iter_mut().filter(|(_, r)| r.path == path).for_each(|(id, r)| change(*id, r));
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
            let id = e.id;
            if e.announced {
                self.emit_for(id, e.finished_event());
            } else {
                self.emit_for(id, EngineEvent::PlayFailed { path: e.path, reason: STOPPED_BEFORE_START.into() });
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
                if !is_cue(e.id) {
                    started.push(EngineEvent::VoiceStarted { voice: e.id, path: e.path.clone(), duration_s: e.duration_s });
                }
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
                    for (id, req) in plays {
                        self.emit_for(id, EngineEvent::PlayFailed { path: req.path, reason: NOT_RESPONDING.into() });
                    }
                }
            }
            if let JobKind::OpenInput(input) = &job.kind {
                self.input_failed(*input, NOT_RESPONDING);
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
        let lost: Vec<u64> = self.inputs.iter().filter(|(_, s)| s.stream.as_ref().is_some_and(|x| x.failed())).map(|(id, _)| *id).collect();
        for id in lost {
            self.input_failed(id, "input device lost");
        }
        self.announce();
        self.close_retired();
        if !self.shared.reaper_paused.load(SeqCst) {
            // Only voices already announced: one that ended before it was adopted still gets its
            // `VoiceStarted` first (a clip shorter than a block).
            self.remove_where(|e| e.announced && e.ended());
        }
        self.expire_jobs(now);
    }
}
