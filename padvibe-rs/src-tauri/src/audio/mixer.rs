//! Pure DSP mixer: no allocation, locks, logging or I/O inside `mix_block`.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::Arc;

use crate::audio::biquad::Filter;
use crate::model::FilterType;

/// Frames a voice reads and processes at a time; each voice's scratch holds this many frames.
pub const SCRATCH_FRAMES: usize = 256;

/// Interleaved f32 audio at the device rate. Implementations must only copy into `dst`
/// (decoded buffers are shared and immutable).
pub trait Source: Send {
    /// Reads up to `frames` frames into `dst` (len >= frames * channels); returns frames read, 0 at the end.
    fn read(&mut self, dst: &mut [f32], frames: usize) -> usize;
    fn cursor_frames(&self) -> usize;
    fn seek(&mut self, frame: usize);
    fn total_frames(&self) -> usize;
    fn channels(&self) -> usize;
}

/// Time constant of the gain smoother.
const SMOOTH_SECONDS: f64 = 0.010;
/// A smoother within this of its target snaps onto it, so it settles exactly.
const SNAP: f32 = 1e-5;

/// A gain that glides to its target with a one-pole filter (time constant 10 ms), so volume
/// changes never step. No allocation; `next` advances one sample.
#[derive(Clone, Copy, Debug)]
pub struct Smoothed {
    current: f32,
    target: f32,
    coef: f32,
}

impl Smoothed {
    /// Starts settled at `value` (a non-finite value is 0).
    pub fn new(value: f32, sample_rate: u32) -> Self {
        let value = if value.is_finite() { value } else { 0.0 };
        let coef = (1.0 - (-1.0 / (SMOOTH_SECONDS * sample_rate.max(1) as f64)).exp()) as f32;
        Smoothed { current: value, target: value, coef }
    }

    /// Non-finite targets are ignored.
    pub fn set_target(&mut self, target: f32) {
        if target.is_finite() {
            self.target = target;
        }
    }

    pub fn value(&self) -> f32 {
        self.current
    }

    /// True when the gain equals its target exactly (constant over a block).
    pub fn settled(&self) -> bool {
        self.current == self.target
    }

    /// Advances one sample and returns the gain for it.
    #[inline]
    pub fn next(&mut self) -> f32 {
        if self.current != self.target {
            let d = self.target - self.current;
            let n = self.current + self.coef * d;
            // Near 1.0 the f32 step can round to nothing before `SNAP`; treat that as arrived too.
            self.current = if d.abs() < SNAP || n == self.current { self.target } else { n };
        }
        self.current
    }
}

#[derive(Clone, Debug)]
pub struct VoiceParams {
    /// Linear gain in `[0, 1]`; the voice starts at it (no ramp from silence).
    pub volume: f32,
    pub looping: bool,
    pub out_channels: Option<Vec<u32>>,
    pub filter_type: FilterType,
    pub filter_freq: f32,
    /// Equal-power fade-in length; the fixed 10 ms linear anti-click fade applies either way
    /// (per sample the lower of the two gains, so they never multiply).
    pub fade_in_frames: usize,
    /// Equal-power fade-out ending at the source's end (`total_frames`, the trim end); only while
    /// not looping. 0: none.
    pub fade_out_frames: usize,
}

/// What the audio thread publishes about one voice, so other threads never touch voice memory.
#[derive(Debug, Default)]
pub struct VoiceMirror {
    cursor: AtomicUsize,
    finished: AtomicBool,
    seeks: AtomicU64,
}

impl VoiceMirror {
    pub fn cursor_frames(&self) -> usize {
        self.cursor.load(Relaxed)
    }

    /// Read after `seeks_applied` to get the state that follows the latest applied seek.
    pub fn finished(&self) -> bool {
        self.finished.load(Acquire)
    }

    /// Seeks the audio thread has applied so far.
    pub fn seeks_applied(&self) -> u64 {
        self.seeks.load(Acquire)
    }
}

pub struct MixVoice {
    pub source: Box<dyn Source>,
    /// Voice gain; set `set_target` to change it smoothly.
    pub volume: Smoothed,
    /// Program send gain (independent of `volume`, after the fades); 0 when not sent. Starts at 0:
    /// replace it with `Smoothed::new(gain, rate)` before the voice plays.
    pub program: Smoothed,
    pub looping: bool,
    pub out_channels: Option<Vec<u32>>,
    /// One biquad per source channel (each needs its own state); allocated at construction.
    filters: Vec<Filter>,
    pub fade_pos: usize,
    pub fade_total: usize,
    fade_in: usize,
    auto_out: usize,
    /// Commanded fade-out: gain `out_from * sqrt(out_left / out_len)`; `out_len == 0`: none.
    out_from: f32,
    out_left: usize,
    out_len: usize,
    pub finished: bool,
    pub id: u64,
    scratch: Vec<f32>,
    mirror: Arc<VoiceMirror>,
}

/// A non-finite cutoff means no filter (never NaN coefficients on the audio thread).
fn filter_kind(kind: FilterType, hz: f32) -> FilterType {
    if hz.is_finite() {
        kind
    } else {
        FilterType::None
    }
}

impl MixVoice {
    /// Allocates: build voices off the audio thread.
    pub fn new(id: u64, source: Box<dyn Source>, params: VoiceParams, sample_rate: u32) -> Self {
        let ch = source.channels().max(1);
        let kind = filter_kind(params.filter_type, params.filter_freq);
        let filter = Filter::new(kind, params.filter_freq, sample_rate as f32);
        let mirror = Arc::new(VoiceMirror::default());
        mirror.cursor.store(source.cursor_frames(), Relaxed);
        MixVoice {
            source,
            volume: Smoothed::new(params.volume, sample_rate),
            program: Smoothed::new(0.0, sample_rate),
            looping: params.looping,
            out_channels: params.out_channels,
            filters: vec![filter; ch],
            fade_pos: 0,
            fade_total: (0.010 * sample_rate as f64) as usize,
            fade_in: params.fade_in_frames,
            auto_out: params.fade_out_frames,
            out_from: 1.0,
            out_left: 0,
            out_len: 0,
            finished: false,
            id,
            scratch: vec![0.0; SCRATCH_FRAMES * ch],
            mirror,
        }
    }

    /// The atomics this voice publishes (cursor, finished, applied seeks).
    pub fn mirror(&self) -> Arc<VoiceMirror> {
        Arc::clone(&self.mirror)
    }

    pub(crate) fn publish(&self) {
        self.mirror.cursor.store(self.source.cursor_frames(), Relaxed);
        self.mirror.finished.store(self.finished, Release);
    }

    /// Moves the cursor (the source clamps it) and clears `finished`, unless a commanded fade-out
    /// has completed (that voice stays over). Audio-thread safe.
    pub fn seek(&mut self, frame: usize) {
        self.source.seek(frame);
        self.finished = self.faded_out();
        self.publish();
        self.mirror.seeks.fetch_add(1, Release);
    }

    fn faded_out(&self) -> bool {
        self.out_len > 0 && self.out_left == 0
    }

    /// Ramps the voice to silence over `frames` (equal-power) from its current fade level, then
    /// sets `finished`. While already fading, only a shorter remaining time is taken (a fade is
    /// never lengthened). Audio-thread safe.
    pub fn fade_out(&mut self, frames: usize) {
        let frames = frames.max(1);
        if self.out_len > 0 && self.out_left <= frames {
            return;
        }
        self.out_from = self.out_gain();
        (self.out_len, self.out_left) = (frames, frames);
    }

    #[inline]
    fn out_gain(&self) -> f32 {
        if self.out_len == 0 {
            1.0
        } else {
            self.out_from * (self.out_left as f32 / self.out_len as f32).sqrt()
        }
    }

    /// Envelope for the next frame at absolute source frame `pos` (advances the fade counters).
    #[inline]
    fn envelope(&mut self, pos: usize, end: usize) -> f32 {
        let mut g = 1.0;
        if self.fade_pos < self.fade_total.max(self.fade_in) {
            let p = self.fade_pos as f32;
            if self.fade_pos < self.fade_total {
                g = p / self.fade_total as f32;
            }
            if self.fade_pos < self.fade_in {
                g = g.min((p / self.fade_in as f32).sqrt());
            }
            self.fade_pos += 1;
        }
        if self.auto_out > 0 && !self.looping {
            let left = end.saturating_sub(pos);
            if left < self.auto_out {
                g *= (left as f32 / self.auto_out as f32).sqrt();
            }
        }
        if self.out_len > 0 {
            g *= self.out_gain();
            self.out_left = self.out_left.saturating_sub(1);
        }
        g
    }

    /// Retunes the filters in place; their state carries over, so a cutoff change does not click.
    pub fn set_filter(&mut self, kind: FilterType, hz: f32, sample_rate: u32) {
        let kind = filter_kind(kind, hz);
        for f in &mut self.filters {
            f.retune(kind, hz, sample_rate as f32);
        }
    }

    /// Fills the scratch with `n` frames, looping if asked. Fewer than `n` means the end was
    /// reached and `finished` is set. A loop that wraps twice without a sample ends the voice.
    /// A short read before the end (`cursor < total`) is an underrun (a stream behind): it also
    /// returns fewer than `n`, but the voice keeps its place and is not finished or rewound.
    fn fill(&mut self, n: usize) -> usize {
        let ch = self.filters.len();
        let (mut got, mut empty_rewinds) = (0, 0);
        while got < n {
            let r = self.source.read(&mut self.scratch[got * ch..n * ch], n - got).min(n - got);
            got += r;
            if r > 0 {
                empty_rewinds = 0;
            }
            if got < n && self.source.cursor_frames() < self.source.total_frames() {
                break; // underrun
            }
            if got < n {
                if self.looping && empty_rewinds < 2 {
                    self.source.seek(0);
                    empty_rewinds += 1;
                } else {
                    self.finished = true;
                    break;
                }
            }
        }
        got
    }

    /// Adds the voice into `out` and, when given and the send is open, its first two channels
    /// (mono on both) times the send gain into `program` (stereo, same frame count).
    fn mix_into(&mut self, out: &mut [f32], out_ch: usize, frames: usize, program: Option<&mut [f32]>) {
        let ch = self.filters.len();
        let filtered = !self.filters[0].is_none();
        let mut program = program.filter(|_| !(self.program.settled() && self.program.value() == 0.0));
        let mut done = 0;
        while done < frames {
            let n = SCRATCH_FRAMES.min(frames - done);
            // Non-looping reads are contiguous from here (the automatic fade-out needs positions).
            let base = self.source.cursor_frames();
            let got = self.fill(n);
            let end = self.source.total_frames();
            for f in 0..got {
                if self.faded_out() {
                    // The commanded fade reached silence: the rest of the block stays silent.
                    self.finished = true;
                    return;
                }
                let env = self.envelope(base + f, end);
                let gain = self.volume.next() * env; // the one place voice gain is applied
                let send = self.program.next() * env;
                let frame = &mut self.scratch[f * ch..(f + 1) * ch];
                let p = program.as_deref_mut().map(|p| &mut p[(done + f) * 2..(done + f) * 2 + 2]);
                let mut sends = [0.0f32; 2];
                for (c, (x, flt)) in frame.iter_mut().zip(self.filters.iter_mut()).enumerate() {
                    let s = if filtered { flt.process(*x) } else { *x };
                    if c < 2 {
                        sends[c] = s * send;
                    }
                    *x = s * gain;
                }
                if let Some(p) = p {
                    p[0] += sends[0];
                    p[1] += if ch == 1 { sends[0] } else { sends[1] };
                }
                let o = (done + f) * out_ch;
                route_into(frame, &mut out[o..o + out_ch], self.out_channels.as_deref());
            }
            if self.faded_out() {
                self.finished = true;
                return;
            }
            if got < n {
                // Finished, or an underrun: the rest of the block is silence from this voice
                // (the bus was zeroed) and the fade-in does not advance over it.
                break;
            }
            done += n;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BlockLevels {
    pub peak_l: f32,
    pub peak_r: f32,
    pub rms_l: f32,
    pub rms_r: f32,
}

/// Adds one voice frame into one output frame. No list: mono goes to channels 0 and 1,
/// otherwise `min(in, out)` channels copy straight. With a list: `out[list[i]] += in[i % in_ch]`,
/// targets beyond the output are ignored.
pub fn route_into(voice_frame: &[f32], out_frame: &mut [f32], list: Option<&[u32]>) {
    let ch_in = voice_frame.len();
    if ch_in == 0 {
        return;
    }
    match list {
        None if ch_in == 1 && out_frame.len() >= 2 => {
            out_frame[0] += voice_frame[0];
            out_frame[1] += voice_frame[0];
        }
        None => {
            for (o, v) in out_frame.iter_mut().zip(voice_frame) {
                *o += *v;
            }
        }
        Some(list) => {
            for (i, &target) in list.iter().enumerate() {
                if let Some(o) = out_frame.get_mut(target as usize) {
                    *o += voice_frame[i % ch_in];
                }
            }
        }
    }
}

/// `mix_block_smoothed` with a fixed master gain (no smoothing across calls).
pub fn mix_block(voices: &mut [MixVoice], master_volume: f32, out: &mut [f32], out_channels: usize) -> BlockLevels {
    mix_block_smoothed(voices, &mut Smoothed::new(master_volume, 48000), out, out_channels)
}

/// Mixes every live voice into `out` (interleaved, `out_channels` wide), applies the smoothed
/// master gain and one `tanh` limiter on the summed bus, and measures channels 0 and 1.
/// Finished voices add silence. The master smoother lives with the device bus.
pub fn mix_block_smoothed(voices: &mut [MixVoice], master: &mut Smoothed, out: &mut [f32], out_channels: usize) -> BlockLevels {
    mix_voices(voices, out, out_channels, None);
    finish_bus(master, out, out_channels)
}

/// Zeroes `out` (and `program`, stereo with the same frame count) and sums every live voice into
/// them; finished voices add silence. No gain stage or limiter yet (`finish_bus`).
pub fn mix_voices(voices: &mut [MixVoice], out: &mut [f32], out_channels: usize, mut program: Option<&mut [f32]>) {
    out.fill(0.0);
    if let Some(p) = program.as_deref_mut() {
        p.fill(0.0);
    }
    if out_channels == 0 {
        return;
    }
    let frames = out.len() / out_channels;
    for v in voices.iter_mut() {
        if !v.finished {
            v.mix_into(out, out_channels, frames, program.as_deref_mut());
        }
        v.publish();
    }
}

/// The device bus's smoothed master gain and `tanh` limiter; levels of channels 0 and 1.
pub fn finish_bus(master: &mut Smoothed, out: &mut [f32], out_channels: usize) -> BlockLevels {
    if out_channels == 0 {
        return BlockLevels::default();
    }
    let frames = out.len() / out_channels;
    let (mut peak, mut sq) = ([0.0f32; 2], [0.0f32; 2]);
    for frame in out.chunks_exact_mut(out_channels) {
        let g = master.next(); // settled: just the constant
        for (c, s) in frame.iter_mut().enumerate() {
            *s = (*s * g).tanh();
            if c < 2 {
                peak[c] = peak[c].max(s.abs());
                sq[c] += *s * *s;
            }
        }
    }
    let n = frames.max(1) as f32;
    BlockLevels { peak_l: peak[0], peak_r: peak[1], rms_l: (sq[0] / n).sqrt(), rms_r: (sq[1] / n).sqrt() }
}
