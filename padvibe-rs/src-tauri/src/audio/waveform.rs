use std::path::Path;

use super::decode::{decode_blocks, decode_file, probe_info, DecodeError};

/// Collects `n` peaks, each the max |sample| over `block` frames (all channels).
struct Peaks {
    channels: usize,
    block: usize,
    n: usize,
    peaks: Vec<f32>,
    cur: f32,
    in_block: usize,
}

impl Peaks {
    fn new(frames: usize, points: usize, channels: usize) -> Self {
        let block = (frames / points.max(1)).max(1);
        Self { channels, block, n: points.min(frames / block), peaks: Vec::new(), cur: 0.0, in_block: 0 }
    }

    /// Feeds interleaved samples; returns false once all peaks are collected.
    fn push(&mut self, samples: &[f32]) -> bool {
        for frame in samples.chunks_exact(self.channels) {
            if self.peaks.len() == self.n {
                return false;
            }
            self.cur = frame.iter().fold(self.cur, |m, s| m.max(s.abs()));
            self.in_block += 1;
            if self.in_block == self.block {
                self.peaks.push(self.cur);
                self.cur = 0.0;
                self.in_block = 0;
            }
        }
        self.peaks.len() < self.n
    }

    fn finish(mut self) -> Vec<f32> {
        let top = self.peaks.iter().cloned().fold(0.0f32, f32::max);
        if top > 0.0 {
            self.peaks.iter_mut().for_each(|p| *p /= top);
        }
        self.peaks
    }
}

/// `(peaks normalized to 0..1, duration in seconds)`. Files with a known frame
/// count are read block by block without holding the whole file in memory.
pub fn waveform(path: &Path, points: usize) -> Result<(Vec<f32>, f64), DecodeError> {
    let (channels, rate, frames) = probe_info(path)?;
    match frames.filter(|f| *f > 0) {
        Some(frames) => {
            let mut p = Peaks::new(frames, points, channels as usize);
            decode_blocks(path, |b| p.push(b))?;
            Ok((p.finish(), frames as f64 / rate as f64))
        }
        None => {
            let d = decode_file(path)?;
            let mut p = Peaks::new(d.frames, points, channels as usize);
            p.push(&d.samples);
            Ok((p.finish(), d.frames as f64 / d.sample_rate as f64))
        }
    }
}
