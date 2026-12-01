//! Per-voice 12 dB/oct low/high-pass biquad (RBJ cookbook, Q = 1/sqrt(2)).

use crate::model::FilterType;

const Q: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// Single-channel biquad (transposed direct form II). `FilterType::None` is a bit-exact pass-through.
#[derive(Clone, Copy, Debug)]
pub struct Filter {
    kind: FilterType,
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Filter {
    /// Cutoff is clamped to 20 Hz ..= 0.45 x sample rate.
    pub fn new(kind: FilterType, cutoff_hz: f32, sample_rate: f32) -> Self {
        let mut f = Filter { kind, b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, z1: 0.0, z2: 0.0 };
        if kind == FilterType::None {
            return f;
        }
        let sr = sample_rate as f64;
        let fc = (cutoff_hz as f64).clamp(20.0, (0.45 * sr).max(20.0));
        let w0 = 2.0 * std::f64::consts::PI * fc / sr;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * Q);
        let (b0, b1) = match kind {
            FilterType::HighPass => ((1.0 + cos) / 2.0, -(1.0 + cos)),
            _ => ((1.0 - cos) / 2.0, 1.0 - cos),
        };
        let a0 = 1.0 + alpha;
        f.b0 = (b0 / a0) as f32;
        f.b1 = (b1 / a0) as f32;
        f.b2 = f.b0;
        f.a1 = (-2.0 * cos / a0) as f32;
        f.a2 = ((1.0 - alpha) / a0) as f32;
        f
    }

    /// New coefficients, same state (no click on a cutoff change). Switching to `None` clears it.
    pub fn retune(&mut self, kind: FilterType, cutoff_hz: f32, sample_rate: f32) {
        let (z1, z2) = if kind == FilterType::None { (0.0, 0.0) } else { (self.z1, self.z2) };
        *self = Filter { z1, z2, ..Filter::new(kind, cutoff_hz, sample_rate) };
    }

    pub fn is_none(&self) -> bool {
        self.kind == FilterType::None
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        if self.kind == FilterType::None {
            return x;
        }
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}
