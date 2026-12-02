//! The Program bus (what goes to air), rendered in the main output device's callback: voice sends
//! (music), sends from other devices through drift rings (music), live inputs, talkover ducking on
//! the music only, a smoothed Program gain, a `tanh` limiter, L/R peaks, and the tap ring the
//! encoder reads. `process` allocates, locks, logs and frees nothing.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*};
use std::sync::Arc;

use rtrb::{Consumer, Producer, RingBuffer};

use super::drift::DriftReader;
use super::mixer::{route_into, Smoothed};

/// Largest block `process` takes; callers split longer device blocks.
pub const PROGRAM_BLOCK: usize = 4096;
/// Seconds of audio the tap ring holds.
pub const TAP_SECONDS: usize = 2;
pub const MAX_INPUTS: usize = 32;
pub const MAX_REMOTES: usize = 16;
/// Talkover opens above -40 dBFS (post fader).
pub const TALK_THRESHOLD: f32 = 0.01;
pub const DUCK_ATTACK_S: f32 = 0.050;
pub const DUCK_RELEASE_S: f32 = 0.600;
pub const DEFAULT_DUCK_DB: f32 = -12.0;

fn load(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Relaxed))
}

fn store(a: &AtomicU32, v: f32) {
    a.store(v.to_bits(), Relaxed)
}

/// Program settings and meters shared between the engine handle and the callback.
pub struct ProgramCtl {
    volume: AtomicU32,
    duck_db: AtomicU32,
    peak: [AtomicU32; 2],
    overruns: AtomicU64,
}

impl Default for ProgramCtl {
    fn default() -> Self {
        ProgramCtl {
            volume: AtomicU32::new(1.0f32.to_bits()),
            duck_db: AtomicU32::new(DEFAULT_DUCK_DB.to_bits()),
            peak: Default::default(),
            overruns: AtomicU64::new(0),
        }
    }
}

impl ProgramCtl {
    /// Linear gain clamped to `[0, 1]`; non-finite is ignored.
    pub fn set_volume(&self, gain: f32) {
        if gain.is_finite() {
            store(&self.volume, gain.clamp(0.0, 1.0));
        }
    }

    pub fn volume(&self) -> f32 {
        load(&self.volume)
    }

    /// Clamped to `[-30, 0]` dB; non-finite is ignored.
    pub fn set_duck_db(&self, db: f32) {
        if db.is_finite() {
            store(&self.duck_db, db.clamp(-30.0, 0.0));
        }
    }

    pub fn duck_db(&self) -> f32 {
        load(&self.duck_db)
    }

    /// Last block's L/R peaks after the limiter.
    pub fn peaks(&self) -> [f32; 2] {
        [load(&self.peak[0]), load(&self.peak[1])]
    }

    /// Frames the tap dropped because its reader was behind.
    pub fn overruns(&self) -> u64 {
        self.overruns.load(Relaxed)
    }
}

/// A live input as the controller configures it. Channels are 0-based device channels: one for
/// mono (played on both sides), two for a stereo pair. `volume` is linear gain (apply the taper).
#[derive(Clone, Debug, PartialEq)]
pub struct InputConfig {
    pub id: u64,
    pub device_name: String,
    pub channels: (u16, Option<u16>),
    pub volume: f32,
    pub mute: bool,
    pub to_program: bool,
    /// Also play it on the main output (the monitor mix).
    pub monitor: bool,
    /// Ducks the music on Program while it is above -40 dBFS.
    pub talkover: bool,
}

/// An input's settings, meters and status, shared with its callback.
#[derive(Default)]
pub struct InputCtl {
    volume: AtomicU32,
    mute: AtomicBool,
    to_program: AtomicBool,
    monitor: AtomicBool,
    talkover: AtomicBool,
    level: [AtomicU32; 2],
    ok: AtomicBool,
}

impl InputCtl {
    pub fn apply(&self, c: &InputConfig) {
        store(&self.volume, if c.volume.is_finite() { c.volume.clamp(0.0, 1.0) } else { 0.0 });
        self.mute.store(c.mute, Relaxed);
        self.to_program.store(c.to_program, Relaxed);
        self.monitor.store(c.monitor, Relaxed);
        self.talkover.store(c.talkover, Relaxed);
    }

    /// Last block's L/R peaks before the fader.
    pub fn level(&self) -> [f32; 2] {
        [load(&self.level[0]), load(&self.level[1])]
    }

    /// False: the device is missing or was lost ("No signal").
    pub fn ok(&self) -> bool {
        self.ok.load(Relaxed)
    }

    pub fn set_ok(&self, ok: bool) {
        self.ok.store(ok, Relaxed);
        if !ok {
            store(&self.level[0], 0.0);
            store(&self.level[1], 0.0);
        }
    }
}

/// The callback's side of a live input.
pub struct InputBus {
    pub id: u64,
    reader: DriftReader,
    ctl: Arc<InputCtl>,
    gain: Smoothed,
}

impl InputBus {
    pub fn new(id: u64, reader: DriftReader, ctl: Arc<InputCtl>, rate: u32) -> Self {
        let g = if ctl.mute.load(Relaxed) { 0.0 } else { load(&ctl.volume) };
        InputBus { id, reader, ctl, gain: Smoothed::new(g, rate) }
    }

    /// Reads `n` frames; adds them to `inp` (Program) and `out` (monitor) as flagged. True when it
    /// is a talkover input above the threshold.
    fn process(&mut self, scratch: &mut [f32], n: usize, inp: &mut [f32], out: &mut [f32], out_ch: usize, pair: Option<[u32; 2]>) -> bool {
        self.reader.read(scratch, n);
        let c = &self.ctl;
        let (to_program, monitor) = (c.to_program.load(Relaxed), c.monitor.load(Relaxed) && out_ch > 0);
        self.gain.set_target(if c.mute.load(Relaxed) { 0.0 } else { load(&c.volume) });
        let (mut pre, mut post) = ([0.0f32; 2], 0.0f32);
        for f in 0..n {
            let g = self.gain.next();
            let frame = [scratch[2 * f] * g, scratch[2 * f + 1] * g];
            for ch in 0..2 {
                pre[ch] = pre[ch].max(scratch[2 * f + ch].abs());
                post = post.max(frame[ch].abs());
            }
            if to_program {
                inp[2 * f] += frame[0];
                inp[2 * f + 1] += frame[1];
            }
            if monitor {
                route_into(&frame, &mut out[f * out_ch..(f + 1) * out_ch], pair.as_ref().map(|p| &p[..]));
            }
        }
        store(&c.level[0], pre[0]);
        store(&c.level[1], pre[1]);
        c.talkover.load(Relaxed) && post > TALK_THRESHOLD
    }
}

/// Program sends from a voice on another output device.
pub struct Remote {
    pub serial: u64,
    pub reader: DriftReader,
}

/// Talkover gain: one-pole toward the duck floor while talking (50 ms) and back to 1 (600 ms).
#[derive(Clone, Copy, Debug)]
pub struct Ducker {
    gain: f32,
    attack: f32,
    release: f32,
}

impl Ducker {
    pub fn new(rate: u32) -> Self {
        let coef = |t: f32| 1.0 - (-1.0 / (t * rate.max(1) as f32)).exp();
        Ducker { gain: 1.0, attack: coef(DUCK_ATTACK_S), release: coef(DUCK_RELEASE_S) }
    }

    pub fn gain(&self) -> f32 {
        self.gain
    }

    #[inline]
    pub fn next(&mut self, talking: bool, floor: f32) -> f32 {
        let target = if talking { floor } else { 1.0 };
        let d = target - self.gain;
        if d != 0.0 {
            let k = if d < 0.0 { self.attack } else { self.release };
            let n = self.gain + k * d;
            self.gain = if d.abs() < 1e-5 || n == self.gain { target } else { n };
        }
        self.gain
    }
}

pub struct ProgramBus {
    tap: Producer<f32>,
    /// The recorder's copy of the tap, on its own ring.
    record: Option<Producer<f32>>,
    ctl: Arc<ProgramCtl>,
    gain: Smoothed,
    duck: Ducker,
    remotes: Vec<Remote>,
    inputs: Vec<InputBus>,
    inp: Vec<f32>,
    scratch: Vec<f32>,
    /// The main output's channel pair, where monitored inputs go (None: the first channels).
    pub monitor_pair: Option<[u32; 2]>,
}

impl ProgramBus {
    /// Allocates: build it off the audio thread. Returns the tap's reader (interleaved stereo at
    /// `rate`, `TAP_SECONDS` deep).
    pub fn new(rate: u32, ctl: Arc<ProgramCtl>) -> (Self, Consumer<f32>) {
        let (tap, reader) = RingBuffer::new(rate.max(1) as usize * TAP_SECONDS * 2);
        let bus = ProgramBus {
            tap,
            record: None,
            gain: Smoothed::new(ctl.volume(), rate),
            ctl,
            duck: Ducker::new(rate),
            remotes: Vec::with_capacity(MAX_REMOTES),
            inputs: Vec::with_capacity(MAX_INPUTS),
            inp: vec![0.0; PROGRAM_BLOCK * 2],
            scratch: vec![0.0; PROGRAM_BLOCK * 2],
            monitor_pair: None,
        };
        (bus, reader)
    }

    /// Allocates: a second tap with the same audio, read independently of the first. Frames are
    /// dropped when its reader is behind.
    pub fn record_tap(&mut self, rate: u32) -> Consumer<f32> {
        let (tap, reader) = RingBuffer::new(rate.max(1) as usize * TAP_SECONDS * 2);
        self.record = Some(tap);
        reader
    }

    /// Err (the input back) when full.
    pub fn add_input(&mut self, i: InputBus) -> Result<(), InputBus> {
        if self.inputs.len() == self.inputs.capacity() {
            return Err(i);
        }
        self.inputs.push(i);
        Ok(())
    }

    pub fn remove_input(&mut self, id: u64) -> Option<InputBus> {
        let i = self.inputs.iter().position(|x| x.id == id)?;
        Some(self.inputs.swap_remove(i))
    }

    pub fn add_remote(&mut self, r: Remote) -> Result<(), Remote> {
        if self.remotes.len() == self.remotes.capacity() {
            return Err(r);
        }
        self.remotes.push(r);
        Ok(())
    }

    pub fn remove_remote(&mut self, serial: u64) -> Option<Remote> {
        let i = self.remotes.iter().position(|x| x.serial == serial)?;
        Some(self.remotes.swap_remove(i))
    }

    pub fn duck_gain(&self) -> f32 {
        self.duck.gain()
    }

    /// `music` holds this block's local voice sends (stereo, at most `PROGRAM_BLOCK` frames) and
    /// is replaced by the finished Program block, which also goes to the tap. Monitored inputs are
    /// added to `out` (the main bus, before its master gain).
    pub fn process(&mut self, music: &mut [f32], out: &mut [f32], out_ch: usize) {
        let n = (music.len() / 2).min(PROGRAM_BLOCK);
        let music = &mut music[..n * 2];
        for r in self.remotes.iter_mut() {
            r.reader.read(&mut self.scratch, n);
            for (m, s) in music.iter_mut().zip(&self.scratch) {
                *m += *s;
            }
        }
        let inp = &mut self.inp[..n * 2];
        inp.fill(0.0);
        let mut talking = false;
        for i in self.inputs.iter_mut() {
            talking |= i.process(&mut self.scratch, n, inp, out, out_ch, self.monitor_pair);
        }
        let floor = 10f32.powf(self.ctl.duck_db() / 20.0);
        self.gain.set_target(self.ctl.volume());
        let mut peak = [0.0f32; 2];
        for (m, i) in music.chunks_exact_mut(2).zip(inp.chunks_exact(2)) {
            let d = self.duck.next(talking, floor);
            let g = self.gain.next();
            for c in 0..2 {
                let s = ((m[c] * d + i[c]) * g).tanh();
                peak[c] = peak[c].max(s.abs());
                m[c] = s;
            }
        }
        store(&self.ctl.peak[0], peak[0]);
        store(&self.ctl.peak[1], peak[1]);
        let fit = (self.tap.slots() / 2).min(n);
        if fit < n {
            // ponytail: an rtrb writer cannot pop, so the newest frames are dropped and counted;
            // the reader discards its backlog when it sees the count move (spec: flush on reconnect).
            self.ctl.overruns.fetch_add((n - fit) as u64, Relaxed);
        }
        if let Ok(chunk) = self.tap.write_chunk_uninit(fit * 2) {
            chunk.fill_from_iter(music.iter().copied());
        }
        if let Some(record) = &mut self.record {
            let fit = (record.slots() / 2).min(n);
            if let Ok(chunk) = record.write_chunk_uninit(fit * 2) {
                chunk.fill_from_iter(music.iter().copied());
            }
        }
    }
}
