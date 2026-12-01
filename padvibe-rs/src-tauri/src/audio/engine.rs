//! The audio engine. Callers talk to an `EngineHandle` that never blocks; one engine thread owns
//! the cache, the sinks and every voice's lifetime; each device callback only mixes.
//!
//! Lessons kept from the old engine's wedges: the callback never ends a stream or a voice (it sets
//! `finished` and writes silence), and it never frees memory: voices go back to the engine thread
//! through a queue and are dropped there. `VoiceFinished` is emitted exactly once, when the engine
//! removes the voice from its table (stop, unload or a reaped natural end).

use std::collections::{HashMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{unbounded, Receiver, RecvTimeoutError, Sender};
use rtrb::{Consumer, Producer, PushError, RingBuffer};

use super::cache::{AudioCache, Loaded};
use super::decode::DecodeError;
use super::mixer::{mix_block_smoothed, BlockLevels, MixVoice, Smoothed, Source, VoiceMirror, VoiceParams};
use super::sink::{OutputSink, RenderFn, SinkError, SinkFactory};
use super::source::CachedSource;
use super::stream_source::StreamSource;
use crate::model::FilterType;

/// How often the engine thread services voices when no command arrives.
const TICK: Duration = Duration::from_millis(10);
/// Voices one device holds at once, counting stopped ones not yet handed back.
pub const MAX_VOICES: usize = 64;
const CMD_QUEUE: usize = 1024;
const CACHE_BUDGET: usize = 600 << 20;
const STREAM_THRESHOLD: usize = 100 << 20;

#[derive(Clone, Debug, PartialEq)]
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
    /// Longest a device open/close may take before the engine is declared wedged (Task 10).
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
    Seek(String, f64),
    Looping(String, bool),
    Volume(String, f32),
    Filter(String, FilterType, f32),
    Unload(String),
    Quit,
    #[doc(hidden)]
    Panic,
}

/// What the engine thread sends a device callback. Nothing here frees memory when applied.
enum AudioCmd {
    Add(MixVoice),
    Remove(u64),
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
}

impl Entry {
    /// Ended in the callback, with every seek we sent already applied (a seek revives it).
    fn ended(&self) -> bool {
        self.mirror.seeks_applied() == self.seeks_sent && self.mirror.finished()
    }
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
        let join_timeout = settings.open_deadline;
        let mut worker = Worker {
            factory,
            settings,
            cache: AudioCache::new(CACHE_BUDGET, STREAM_THRESHOLD),
            devices: HashMap::new(),
            shared: shared.clone(),
            master: master.clone(),
            events: ev_tx.clone(),
        };
        let running = shared.running.clone();
        let thread = thread::Builder::new()
            .name("padvibe-engine".into())
            .spawn(move || {
                let _exited = exited_tx; // dropped last: tells the joiner we are done
                worker.run(rx);
                drop(worker); // devices (and their streams) close here, on this thread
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
            let _ = self.inner.ev_tx.send(EngineEvent::PlayFailed { path: req.path, reason: "audio engine stopped".into() });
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
            .map(|e| VoiceInfo {
                voice: e.id,
                path: e.path.clone(),
                position_s: e.mirror.cursor_frames() as f64 / e.rate as f64,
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

/// One open output stream, seen from the engine thread.
struct Device {
    _sink: Box<dyn OutputSink>,
    rate: u32,
    cmds: Producer<AudioCmd>,
    /// Commands waiting for room in `cmds`, kept in order.
    pending: VecDeque<AudioCmd>,
    returned: Consumer<MixVoice>,
    /// Voices sent and not yet handed back. Capped at MAX_VOICES, so the callback's voice list
    /// and its return queue can never fill up.
    in_flight: usize,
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
}

/// Opens a device stream. Touches no engine state, so it can move to a helper thread with a
/// deadline (Task 10).
fn open_device(factory: &dyn SinkFactory, name: &str, buffer_frames: u32, master: &Arc<AtomicU32>) -> Result<(Device, Arc<Levels>), SinkError> {
    let (cmds, cmd_rx) = RingBuffer::new(CMD_QUEUE);
    let (ret_tx, returned) = RingBuffer::new(MAX_VOICES);
    let levels = Arc::new(Levels::default());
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
    };
    let f: RenderFn = Box::new(move |out| render.run(out));
    let sink = factory.open(name, buffer_frames, f)?;
    let (rate, ch) = (sink.sample_rate(), sink.channels());
    if rate == 0 || ch == 0 {
        return Err(SinkError::Open(format!("device reports {rate} Hz, {ch} channels")));
    }
    rate_cell.store(rate, Relaxed); // before `channels`, whose Release publishes it
    channels.store(ch as usize, Release);
    Ok((Device { _sink: sink, rate, cmds, pending: VecDeque::new(), returned, in_flight: 0 }, levels))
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
}

impl Render {
    fn run(&mut self, out: &mut [f32]) {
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

struct Worker {
    factory: Arc<dyn SinkFactory>,
    settings: EngineSettings,
    cache: AudioCache,
    // ponytail: devices stay open until the engine stops; closing idle ones comes with Task 10.
    devices: HashMap<String, Device>,
    shared: Arc<Shared>,
    master: Arc<AtomicU32>,
    events: Sender<EngineEvent>,
}

impl Worker {
    fn run(&mut self, rx: Receiver<Cmd>) {
        loop {
            let step = catch_unwind(AssertUnwindSafe(|| {
                match rx.recv_timeout(TICK) {
                    Ok(Cmd::Quit) | Err(RecvTimeoutError::Disconnected) => return false,
                    Ok(cmd) => self.handle(cmd),
                    Err(RecvTimeoutError::Timeout) => {}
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
                            self.emit(EngineEvent::PlayFailed { path: req.path, reason: "audio engine stopped".into() });
                        }
                    }
                    return;
                }
            }
        }
    }

    fn emit(&self, e: EngineEvent) {
        // ponytail: unbounded; the controller drains it. Bound it if a stuck reader ever matters.
        let _ = self.events.send(e);
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Play(id, req) => {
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
            Cmd::StopPath(path) => self.remove_where(|e| e.path == path),
            Cmd::StopAll => self.remove_where(|_| true),
            Cmd::Unload(path) => {
                self.remove_where(|e| e.path == path);
                self.cache.evict(Path::new(&path));
            }
            Cmd::Seek(path, secs) => self.for_path(&path, |e| {
                e.seeks_sent += 1;
                // NaN and negatives go to 0; huge values saturate and the source clamps them.
                AudioCmd::Seek(e.id, (secs.max(0.0) * e.rate as f64) as usize)
            }),
            Cmd::Looping(path, on) => self.for_path(&path, |e| {
                e.looping = on;
                AudioCmd::Looping(e.id, on)
            }),
            Cmd::Volume(path, v) => self.for_path(&path, |e| AudioCmd::Volume(e.id, v)),
            Cmd::Filter(path, kind, hz) => self.for_path(&path, |e| AudioCmd::Filter(e.id, kind, hz, e.rate)),
            Cmd::Quit => {}
            Cmd::Panic => panic!("injected test panic"),
        }
    }

    fn play(&mut self, id: u64, req: &PlayRequest) -> Result<(), String> {
        let path = Path::new(&req.path);
        let failed = |e: DecodeError| {
            tracing::debug!(path = %req.path, error = %e, "decode failed");
            decode_reason(&e).to_string()
        };
        let loaded = self.cache.get_or_load(path).map_err(failed)?; // fail before opening a device
        let name = match &req.device_name {
            Some(n) => n.clone(),
            None => self.factory.default_name().ok_or("no audio output device")?,
        };
        let rate = self.device(&name)?.rate;
        // Resampled once per path and rate, then shared by every voice (counted in the cache budget).
        let loaded = match loaded {
            Loaded::Cached(d) if d.sample_rate != rate => self.cache.get_at_rate(path, rate).map_err(failed)?,
            other => other,
        };
        self.shared.resamples.store(self.cache.resample_count(), SeqCst);
        let dev = self.devices.get_mut(&name).expect("opened above");
        if dev.in_flight >= MAX_VOICES {
            return Err("too many sounds playing".into());
        }
        let mut source: Box<dyn Source> = match loaded {
            Loaded::Cached(d) => Box::new(CachedSource::new(d, rate)),
            Loaded::Stream(info) => Box::new(StreamSource::open(info, rate, rate as usize).map_err(|_| "cannot read file")?),
        };
        let total = source.total_frames();
        if req.start_seconds.is_finite() && req.start_seconds > 0.0 {
            source.seek(((req.start_seconds * rate as f64) as usize).min(total));
        }
        let params = VoiceParams {
            volume: sane_volume(req.volume),
            looping: req.looping,
            out_channels: req.output_channels.clone(),
            filter_type: req.filter_type,
            filter_freq: req.filter_hz,
        };
        let voice = MixVoice::new(id, source, params, rate);
        let mirror = voice.mirror();
        dev.send(AudioCmd::Add(voice));
        dev.in_flight += 1;
        let duration_s = total as f64 / rate as f64;
        lock(&self.shared).voices.push(Entry {
            id,
            path: req.path.clone(),
            device: name,
            rate,
            duration_s,
            looping: req.looping,
            mirror,
            seeks_sent: 0,
        });
        self.emit(EngineEvent::VoiceStarted { voice: id, path: req.path.clone(), duration_s });
        Ok(())
    }

    /// The open device called `name`, opening it first if needed.
    fn device(&mut self, name: &str) -> Result<&mut Device, String> {
        if !self.devices.contains_key(name) {
            let (dev, levels) = open_device(&*self.factory, name, self.settings.buffer_frames, &self.master)
                .map_err(|e| format!("cannot open output device: {e}"))?;
            lock(&self.shared).levels.push(levels);
            self.devices.insert(name.to_string(), dev);
            let rates: Vec<u32> = self.devices.values().map(|d| d.rate).collect();
            self.cache.retain_rates(&rates);
        }
        Ok(self.devices.get_mut(name).expect("just inserted"))
    }

    /// Sends one command per voice of `path`, built (and the entry updated) by `make`.
    fn for_path(&mut self, path: &str, mut make: impl FnMut(&mut Entry) -> AudioCmd) {
        let mut t = lock(&self.shared);
        for e in t.voices.iter_mut().filter(|e| e.path == path) {
            let cmd = make(e);
            if let Some(d) = self.devices.get_mut(&e.device) {
                d.send(cmd);
            }
        }
    }

    /// Takes matching voices out of the table, tells their callbacks to hand them back, and
    /// emits `VoiceFinished` for each (the only place it is emitted).
    fn remove_where(&mut self, pred: impl Fn(&Entry) -> bool) {
        let gone: Vec<Entry> = {
            let mut t = lock(&self.shared);
            if !t.voices.iter().any(&pred) {
                return;
            }
            let (gone, keep) = std::mem::take(&mut t.voices).into_iter().partition(&pred);
            t.voices = keep;
            gone
        };
        for e in gone {
            if let Some(d) = self.devices.get_mut(&e.device) {
                d.send(AudioCmd::Remove(e.id));
            }
            let position_s = e.mirror.cursor_frames() as f64 / e.rate as f64;
            let ended = e.ended();
            self.emit(EngineEvent::VoiceFinished { voice: e.id, path: e.path, position_s, ended });
        }
    }

    fn service(&mut self) {
        for d in self.devices.values_mut() {
            d.service();
        }
        if !self.shared.reaper_paused.load(SeqCst) {
            self.remove_where(Entry::ended);
        }
    }
}
