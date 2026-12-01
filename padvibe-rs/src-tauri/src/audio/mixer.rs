//! Pure DSP mixer: no allocation, locks, logging or I/O inside `mix_block`.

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

#[derive(Clone, Debug)]
pub struct VoiceParams {
    pub volume: f32,
    pub looping: bool,
    pub out_channels: Option<Vec<u32>>,
    pub filter_type: FilterType,
    pub filter_freq: f32,
}

pub struct MixVoice {
    pub source: Box<dyn Source>,
    pub volume: f32,
    pub looping: bool,
    pub out_channels: Option<Vec<u32>>,
    /// One biquad per source channel (each needs its own state); allocated at construction.
    pub filters: Vec<Filter>,
    pub fade_pos: usize,
    pub fade_total: usize,
    pub finished: bool,
    pub id: u64,
    scratch: Vec<f32>,
}

impl MixVoice {
    pub fn new(id: u64, source: Box<dyn Source>, params: VoiceParams, sample_rate: u32) -> Self {
        let ch = source.channels().max(1);
        let filter = Filter::new(params.filter_type, params.filter_freq, sample_rate as f32);
        MixVoice {
            source,
            volume: params.volume,
            looping: params.looping,
            out_channels: params.out_channels,
            filters: vec![filter; ch],
            fade_pos: 0,
            fade_total: (0.010 * sample_rate as f64) as usize,
            finished: false,
            id,
            scratch: vec![0.0; SCRATCH_FRAMES * ch],
        }
    }

    /// Fills the scratch with `n` frames, looping if asked. Fewer than `n` means the end was
    /// reached and `finished` is set. A loop that wraps twice without a sample ends the voice.
    fn fill(&mut self, n: usize) -> usize {
        let ch = self.filters.len();
        let (mut got, mut empty_rewinds) = (0, 0);
        while got < n {
            let r = self.source.read(&mut self.scratch[got * ch..n * ch], n - got).min(n - got);
            got += r;
            if r > 0 {
                empty_rewinds = 0;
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

    fn mix_into(&mut self, out: &mut [f32], out_ch: usize, frames: usize, master: f32) {
        let ch = self.filters.len();
        let filtered = !self.filters[0].is_none();
        let mut done = 0;
        while done < frames {
            let n = SCRATCH_FRAMES.min(frames - done);
            let got = self.fill(n);
            for f in 0..got {
                let fade = if self.fade_pos < self.fade_total {
                    let g = self.fade_pos as f32 / self.fade_total as f32;
                    self.fade_pos += 1;
                    g
                } else {
                    1.0
                };
                let gain = self.volume * master * fade;
                let frame = &mut self.scratch[f * ch..(f + 1) * ch];
                for (x, flt) in frame.iter_mut().zip(self.filters.iter_mut()) {
                    let s = if filtered { flt.process(*x) } else { *x };
                    *x = s * gain;
                }
                let o = (done + f) * out_ch;
                route_into(frame, &mut out[o..o + out_ch], self.out_channels.as_deref());
            }
            if self.finished {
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

/// Mixes every live voice into `out` (interleaved, `out_channels` wide), applies one `tanh`
/// limiter on the summed bus, and measures channels 0 and 1. Finished voices add silence.
pub fn mix_block(voices: &mut [MixVoice], master_volume: f32, out: &mut [f32], out_channels: usize) -> BlockLevels {
    out.fill(0.0);
    if out_channels == 0 {
        return BlockLevels::default();
    }
    let frames = out.len() / out_channels;
    for v in voices.iter_mut().filter(|v| !v.finished) {
        v.mix_into(out, out_channels, frames, master_volume);
    }

    let (mut peak, mut sq) = ([0.0f32; 2], [0.0f32; 2]);
    for frame in out.chunks_exact_mut(out_channels) {
        for (c, s) in frame.iter_mut().enumerate() {
            *s = s.tanh();
            if c < 2 {
                peak[c] = peak[c].max(s.abs());
                sq[c] += *s * *s;
            }
        }
    }
    let n = frames.max(1) as f32;
    BlockLevels { peak_l: peak[0], peak_r: peak[1], rms_l: (sq[0] / n).sqrt(), rms_r: (sq[1] / n).sqrt() }
}
