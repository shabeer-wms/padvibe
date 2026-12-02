//! A stereo ring between two audio callbacks on different clocks (another output device, or an
//! input device, feeding the main device's Program bus). The writer pushes frames at its rate; the
//! reader pulls at its own through a linear-interpolating resampler whose ratio tracks the fill
//! level (PI loop, correction clamped to +-1%) so the ring sits at a target latency (40 ms).
//! Neither side allocates, locks or blocks: a full ring drops the incoming frames (counted), an
//! empty one plays silence and re-primes (counted).
// ponytail: stereo only; every user (Program sends, live inputs) is stereo.

use rtrb::{Consumer, Producer, RingBuffer};

/// Largest correction of the nominal rate ratio.
pub const DRIFT_MAX: f64 = 0.01;
/// Default latency the reader holds.
pub const DRIFT_TARGET_S: f64 = 0.040;
/// Fill-level averaging time constant (hides the sawtooth of block-wise writes and reads).
const AVG_S: f64 = 0.2;
/// PI gains on the relative fill error; about 1 rad/s and critically damped at a 40 ms target.
const KP: f64 = 0.08;
const KI: f64 = 0.04;
/// More than this above the target is a stall, not drift: skip to the target at once.
const RESYNC_EXCESS_S: f64 = 0.25;

/// `(writer, reader)` holding up to `capacity_frames` stereo frames. Call `set_rates` on the
/// reader before it runs (it plays silence until then).
pub fn drift_ring(capacity_frames: usize) -> (DriftWriter, DriftReader) {
    let (prod, cons) = RingBuffer::new(capacity_frames.max(2) * 2);
    let reader = DriftReader {
        cons,
        nominal: 0.0,
        target: 0.0,
        in_rate: 0.0,
        out_rate: 0.0,
        avg: 0.0,
        integ: 0.0,
        corr: 0.0,
        frac: 0.0,
        a: [0.0; 2],
        b: [0.0; 2],
        primed: false,
        underruns: 0,
    };
    (DriftWriter { prod, dropped: 0 }, reader)
}

pub struct DriftWriter {
    prod: Producer<f32>,
    dropped: u64,
}

impl DriftWriter {
    /// Pushes one frame; false (and counted) when the ring is full.
    #[inline]
    pub fn push_frame(&mut self, l: f32, r: f32) -> bool {
        if self.prod.slots() < 2 {
            self.dropped += 1;
            return false;
        }
        let _ = self.prod.push(l);
        let _ = self.prod.push(r);
        true
    }

    /// Pushes interleaved stereo frames; the ones that do not fit are dropped and counted.
    pub fn write(&mut self, stereo: &[f32]) {
        for f in stereo.chunks_exact(2) {
            self.push_frame(f[0], f[1]);
        }
    }

    /// Frames dropped because the ring was full.
    pub fn dropped_frames(&self) -> u64 {
        self.dropped
    }
}

pub struct DriftReader {
    cons: Consumer<f32>,
    /// Input frames per output frame at the nominal rates.
    nominal: f64,
    /// Target fill in input frames.
    target: f64,
    in_rate: f64,
    out_rate: f64,
    avg: f64,
    integ: f64,
    corr: f64,
    /// Position between `a` and `b`, in input frames.
    frac: f64,
    a: [f32; 2],
    b: [f32; 2],
    primed: bool,
    underruns: u64,
}

impl DriftReader {
    pub fn set_rates(&mut self, in_rate: u32, out_rate: u32, target_s: f64) {
        self.in_rate = in_rate as f64;
        self.out_rate = out_rate.max(1) as f64;
        self.nominal = self.in_rate / self.out_rate;
        self.target = (target_s * self.in_rate).max(1.0);
    }

    /// Frames waiting in the ring.
    pub fn fill_frames(&self) -> usize {
        self.cons.slots() / 2
    }

    /// The averaged fill level in seconds of input.
    pub fn fill_s(&self) -> f64 {
        if self.in_rate > 0.0 {
            self.avg / self.in_rate
        } else {
            0.0
        }
    }

    /// Current relative correction of the nominal ratio (+0.01: reading 1% faster).
    pub fn correction(&self) -> f64 {
        self.corr
    }

    /// Times the ring ran dry while playing.
    pub fn underruns(&self) -> u64 {
        self.underruns
    }

    #[inline]
    fn pop_frame(&mut self) -> Option<[f32; 2]> {
        if self.cons.slots() < 2 {
            return None;
        }
        Some([self.cons.pop().unwrap_or(0.0), self.cons.pop().unwrap_or(0.0)])
    }

    fn skip(&mut self, frames: usize) {
        if let Ok(chunk) = self.cons.read_chunk(frames * 2) {
            chunk.commit_all();
        }
    }

    /// Overwrites `frames` interleaved stereo frames of `out` at the output rate.
    pub fn read(&mut self, out: &mut [f32], frames: usize) {
        let out = &mut out[..frames * 2];
        if self.nominal <= 0.0 {
            out.fill(0.0);
            return;
        }
        let fill = self.fill_frames() as f64;
        if !self.primed {
            if fill < self.target {
                out.fill(0.0);
                return;
            }
            self.skip((fill - self.target) as usize);
            match (self.pop_frame(), self.pop_frame()) {
                (Some(a), Some(b)) => (self.a, self.b, self.frac) = (a, b, 0.0),
                _ => {
                    out.fill(0.0);
                    return;
                }
            }
            self.primed = true;
            self.avg = self.target;
        } else if fill > self.target + RESYNC_EXCESS_S * self.in_rate {
            self.skip((fill - self.target) as usize);
            self.avg = self.target;
        } else {
            let dt = frames as f64 / self.out_rate;
            self.avg += (fill - self.avg) * (dt / AVG_S).min(1.0);
            let e = (self.avg - self.target) / self.target;
            self.integ = (self.integ + KI * e * dt).clamp(-DRIFT_MAX, DRIFT_MAX);
            self.corr = (KP * e + self.integ).clamp(-DRIFT_MAX, DRIFT_MAX);
        }
        let step = self.nominal * (1.0 + self.corr);
        for f in 0..frames {
            while self.frac >= 1.0 {
                self.a = self.b;
                match self.pop_frame() {
                    Some(b) => self.b = b,
                    None => {
                        self.underruns += 1;
                        self.primed = false;
                        out[f * 2..].fill(0.0);
                        return;
                    }
                }
                self.frac -= 1.0;
            }
            let t = self.frac as f32;
            out[f * 2] = self.a[0] + (self.b[0] - self.a[0]) * t;
            out[f * 2 + 1] = self.a[1] + (self.b[1] - self.a[1]) * t;
            self.frac += step;
        }
    }
}
