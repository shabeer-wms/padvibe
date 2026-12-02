//! Fully decoded sources, resampled once to the device rate.

use std::sync::Arc;

use audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler};

use super::decode::Decoded;
use super::mixer::Source;

const CHUNK: usize = 1024;

/// Chunked FFT resampling of interleaved f32 for whole clips and streams alike:
/// `push` input in any block size, then `finish` to flush the tail. The startup
/// delay is trimmed and the total output is exactly `round(in * out_rate / in_rate)`
/// frames. Runs off the audio thread (it allocates).
pub(crate) struct Resample {
    rs: Fft<f32>,
    ch: usize,
    ratio: (u64, u64),
    pending: Vec<f32>,
    inbuf: Vec<f32>,
    outbuf: Vec<f32>,
    skip: usize,
    in_frames: usize,
    emitted: usize,
}

impl Resample {
    pub(crate) fn new(in_rate: u32, out_rate: u32, ch: usize) -> Self {
        let rs = Fft::<f32>::new(in_rate as usize, out_rate as usize, CHUNK, ch, FixedSync::Input)
            .expect("valid resampler parameters");
        Self {
            ch,
            ratio: (out_rate as u64, in_rate as u64),
            pending: Vec::new(),
            inbuf: vec![0.0; rs.input_frames_max() * ch],
            outbuf: vec![0.0; rs.output_frames_max() * ch],
            skip: rs.output_delay(),
            in_frames: 0,
            emitted: 0,
            rs,
        }
    }

    /// One resampler call over `frames` valid frames of `chunk` (zero-padded when short).
    fn run(&mut self, chunk: Option<&[f32]>, frames: usize, out: &mut Vec<f32>) {
        let (ch, need) = (self.ch, self.rs.input_frames_next());
        let indexing = Indexing { partial_len: (frames < need).then_some(frames), ..Indexing::new() };
        let src: &[f32] = match chunk {
            Some(c) if frames == need => c,
            _ => {
                self.inbuf.fill(0.0);
                if let Some(c) = chunk {
                    self.inbuf[..frames * ch].copy_from_slice(&c[..frames * ch]);
                }
                &self.inbuf
            }
        };
        let input = InterleavedSlice::new(src, ch, need).expect("input size");
        let cap = self.outbuf.len() / ch;
        let mut output = InterleavedSlice::new_mut(&mut self.outbuf, ch, cap).expect("output size");
        let (_, written) = self.rs.process_into_buffer(&input, &mut output, Some(&indexing)).expect("resample");
        let skip = self.skip.min(written);
        self.skip -= skip;
        out.extend_from_slice(&self.outbuf[skip * ch..written * ch]);
        self.emitted += written - skip;
    }

    pub(crate) fn push(&mut self, mut input: &[f32], out: &mut Vec<f32>) {
        let ch = self.ch;
        self.in_frames += input.len() / ch;
        loop {
            let need = self.rs.input_frames_next() * ch;
            if self.pending.is_empty() && input.len() >= need {
                self.run(Some(&input[..need]), need / ch, out);
                input = &input[need..];
                continue;
            }
            let take = (need - self.pending.len()).min(input.len());
            self.pending.extend_from_slice(&input[..take]);
            input = &input[take..];
            if self.pending.len() < need {
                return;
            }
            let full = std::mem::take(&mut self.pending);
            self.run(Some(&full), need / ch, out);
            self.pending = full;
            self.pending.clear();
        }
    }

    pub(crate) fn finish(&mut self, out: &mut Vec<f32>) {
        let expected = ((self.in_frames as u64 * self.ratio.0 + self.ratio.1 / 2) / self.ratio.1) as usize;
        let (start, before) = (out.len(), self.emitted);
        let tail = std::mem::take(&mut self.pending);
        if !tail.is_empty() {
            self.run(Some(&tail), tail.len() / self.ch, out);
        }
        while self.emitted < expected {
            self.run(None, 0, out);
        }
        out.truncate(start + expected.saturating_sub(before) * self.ch);
    }
}

/// Frames in `frames` source frames after resampling `from` -> `to`.
pub(crate) fn scaled_frames(frames: usize, from: u32, to: u32) -> usize {
    ((frames as u64 * to as u64 + from as u64 / 2) / from as u64) as usize
}

/// A decoded file at the device rate. `read` only copies from the shared immutable buffer.
pub struct CachedSource {
    samples: Arc<[f32]>,
    channels: usize,
    frames: usize,
    pos: usize,
}

impl CachedSource {
    /// Resamples once (here, never on the audio thread) when the rates differ.
    pub fn new(decoded: Arc<Decoded>, device_rate: u32) -> CachedSource {
        let channels = (decoded.channels as usize).max(1);
        let samples: Arc<[f32]> = if decoded.sample_rate == device_rate {
            decoded.samples.clone()
        } else {
            let mut rs = Resample::new(decoded.sample_rate, device_rate, channels);
            let mut out = Vec::with_capacity(decoded.samples.len() * device_rate as usize / decoded.sample_rate as usize + CHUNK);
            rs.push(&decoded.samples[..decoded.frames * channels], &mut out);
            rs.finish(&mut out);
            out.into()
        };
        CachedSource { frames: samples.len() / channels, samples, channels, pos: 0 }
    }
}

impl Source for CachedSource {
    fn read(&mut self, dst: &mut [f32], frames: usize) -> usize {
        let n = frames.min(self.frames - self.pos);
        let ch = self.channels;
        dst[..n * ch].copy_from_slice(&self.samples[self.pos * ch..(self.pos + n) * ch]);
        self.pos += n;
        n
    }

    fn cursor_frames(&self) -> usize {
        self.pos
    }

    fn seek(&mut self, frame: usize) {
        self.pos = frame.min(self.frames);
    }

    fn total_frames(&self) -> usize {
        self.frames
    }

    fn channels(&self) -> usize {
        self.channels
    }
}

/// Plays the trim region `[start, end)` of another source. The cursor stays in absolute frames
/// of the file; `total_frames` is the region end, so the mixer's "end only when cursor >= total"
/// (and a stream's underrun) apply to the region; seeks clamp into it, so the mixer's loop
/// rewind (`seek(0)`) lands on `start`. `end: None` follows the inner source's (possibly
/// shrinking, for a stream) end.
pub struct Region {
    inner: Box<dyn Source>,
    start: usize,
    end: usize,
}

impl Region {
    /// Seeks the inner source to `start`. Allocation-free afterwards.
    pub fn new(mut inner: Box<dyn Source>, start: usize, end: Option<usize>) -> Region {
        let start = start.min(inner.total_frames());
        let end = end.unwrap_or(usize::MAX).max(start);
        if inner.cursor_frames() != start {
            inner.seek(start);
        }
        Region { inner, start, end }
    }
}

impl Source for Region {
    fn read(&mut self, dst: &mut [f32], frames: usize) -> usize {
        let n = frames.min(self.total_frames().saturating_sub(self.inner.cursor_frames()));
        if n == 0 {
            return 0;
        }
        self.inner.read(dst, n)
    }

    fn cursor_frames(&self) -> usize {
        self.inner.cursor_frames()
    }

    fn seek(&mut self, frame: usize) {
        self.inner.seek(frame.max(self.start).min(self.total_frames()));
    }

    fn total_frames(&self) -> usize {
        self.end.min(self.inner.total_frames())
    }

    fn channels(&self) -> usize {
        self.inner.channels()
    }
}
