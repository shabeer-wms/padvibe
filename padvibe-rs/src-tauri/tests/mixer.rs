use padvibe_lib::audio::biquad::Filter;
use padvibe_lib::audio::source::{CachedSource, Region};
use padvibe_lib::audio::mixer::{mix_block, mix_block_smoothed, route_into, BlockLevels, MixVoice, Smoothed, Source, VoiceParams, SCRATCH_FRAMES};
use padvibe_lib::model::FilterType;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

// Counts allocations made by the current thread while armed (other test threads are unaffected).
struct Counting;
thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let _ = ARMED.try_with(|a| {
            if a.get() {
                let _ = ALLOCS.try_with(|n| n.set(n.get() + 1));
            }
        });
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let _ = ARMED.try_with(|a| {
            if a.get() {
                let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
            }
        });
        System.realloc(p, l, n)
    }
}
#[global_allocator]
static A: Counting = Counting;

struct VecSource {
    data: Arc<[f32]>,
    ch: usize,
    cur: usize,
    reads: Arc<AtomicUsize>,
    seeks: Arc<AtomicUsize>,
}

impl VecSource {
    fn new(data: Vec<f32>, ch: usize) -> Self {
        Self::shared(data.into(), ch)
    }
    fn shared(data: Arc<[f32]>, ch: usize) -> Self {
        VecSource { data, ch, cur: 0, reads: Default::default(), seeks: Default::default() }
    }
}

impl Source for VecSource {
    fn read(&mut self, dst: &mut [f32], frames: usize) -> usize {
        self.reads.fetch_add(1, Ordering::Relaxed);
        let n = frames.min(self.total_frames() - self.cur);
        dst[..n * self.ch].copy_from_slice(&self.data[self.cur * self.ch..(self.cur + n) * self.ch]);
        self.cur += n;
        n
    }
    fn cursor_frames(&self) -> usize {
        self.cur
    }
    fn seek(&mut self, frame: usize) {
        self.seeks.fetch_add(1, Ordering::Relaxed);
        self.cur = frame.min(self.total_frames());
    }
    fn total_frames(&self) -> usize {
        self.data.len() / self.ch
    }
    fn channels(&self) -> usize {
        self.ch
    }
}

fn params(volume: f32, looping: bool, out_channels: Option<Vec<u32>>) -> VoiceParams {
    VoiceParams { volume, looping, out_channels, filter_type: FilterType::None, filter_freq: 20000.0, fade_in_frames: 0, fade_out_frames: 0 }
}

fn voice(data: Vec<f32>, ch: usize, p: VoiceParams) -> MixVoice {
    MixVoice::new(1, Box::new(VecSource::new(data, ch)), p, 48000)
}

/// A voice with its 10 ms fade-in already played out.
fn voice_no_fade(data: Vec<f32>, ch: usize, p: VoiceParams) -> MixVoice {
    let mut v = voice(data, ch, p);
    v.fade_pos = v.fade_total;
    v
}

fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-6, "{a} != {b}");
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

fn hash(x: &[f32]) -> u64 {
    let mut h = DefaultHasher::new();
    x.iter().for_each(|v| v.to_bits().hash(&mut h));
    h.finish()
}

#[test]
fn mono_duplicates_to_ch0_and_ch1() {
    let mut out = [0.0; 4];
    route_into(&[0.7], &mut out, None);
    assert_eq!(out, [0.7, 0.7, 0.0, 0.0]);
    let mut one = [0.0; 1];
    route_into(&[0.7], &mut one, None);
    assert_eq!(one, [0.7]);
}

#[test]
fn equal_channel_counts_copy_straight() {
    let mut out = [0.0; 3];
    route_into(&[0.1, 0.2, 0.3], &mut out, None);
    assert_eq!(out, [0.1, 0.2, 0.3]);
}

#[test]
fn unequal_copies_min_channels() {
    let mut out = [0.0; 4];
    route_into(&[0.1, 0.2], &mut out, None);
    assert_eq!(out, [0.1, 0.2, 0.0, 0.0]);
    let mut out = [0.0; 2];
    route_into(&[0.1, 0.2, 0.3, 0.4], &mut out, None);
    assert_eq!(out, [0.1, 0.2]);
}

#[test]
fn explicit_list_routes_i_mod_in_channels_and_ignores_out_of_range_targets() {
    let mut out = [0.0; 4];
    // i=0 -> ch3 gets in[0]; i=1 -> ch0 gets in[1]; i=2 -> ch5 is out of range (would be in[0])
    route_into(&[0.1, 0.2], &mut out, Some(&[3, 0, 5]));
    assert_eq!(out, [0.2, 0.0, 0.0, 0.1]);
    // i % in_channels wraps: mono source feeds every listed target
    let mut out = [0.0; 4];
    route_into(&[0.5], &mut out, Some(&[1, 2]));
    assert_eq!(out, [0.0, 0.5, 0.5, 0.0]);
    // routing accumulates into the frame
    route_into(&[0.5], &mut out, Some(&[1]));
    assert_eq!(out[1], 1.0);
}

#[test]
fn six_and_eight_channel_sources_on_stereo_output() {
    for ch in [6usize, 8] {
        let frame: Vec<f32> = (1..=ch).map(|c| c as f32 * 0.05).collect();
        let data: Vec<f32> = frame.iter().chain(frame.iter()).copied().collect();
        let mut v = [voice_no_fade(data, ch, params(1.0, false, None))];
        let mut out = [0.0; 4];
        mix_block(&mut v, 1.0, &mut out, 2);
        close(out[0], 0.05f32.tanh());
        close(out[1], 0.10f32.tanh());
        close(out[2], 0.05f32.tanh());
        close(out[3], 0.10f32.tanh());
    }
}

#[test]
fn fade_in_is_10ms_linear_and_there_is_no_fade_out() {
    // 1 kHz: fade_total = 10 frames.
    let mk = |data| MixVoice::new(1, Box::new(VecSource::new(data, 1)), params(1.0, false, None), 1000);
    let mut v = [mk(vec![0.1; 30])];
    assert_eq!(v[0].fade_total, 10);
    // 7-frame blocks: the ramp must continue across blocks.
    let mut got = Vec::new();
    for _ in 0..3 {
        let mut out = [0.0; 14];
        mix_block(&mut v, 1.0, &mut out, 2);
        got.extend(out.chunks(2).map(|f| f[0]));
    }
    for (i, g) in got.iter().take(21).enumerate() {
        let ramp = (i.min(10)) as f32 / 10.0;
        close(*g, (0.1 * ramp).tanh());
    }
    assert_eq!(got[0], 0.0);
    // Run to the very end of the source: the last frames are at full level (no fade-out).
    let mut out = [0.0; 18];
    mix_block(&mut v, 1.0, &mut out, 2);
    close(out[16], 0.1f32.tanh());
    close(out[17], 0.1f32.tanh());
    assert!(!v[0].finished);
    // 44.1 kHz rounds down like the old engine.
    assert_eq!(MixVoice::new(1, Box::new(VecSource::new(vec![0.0], 1)), params(1.0, false, None), 44100).fade_total, 441);
}

#[test]
fn voices_sum_then_tanh_applies_once_on_the_bus() {
    let mut v = [
        voice_no_fade(vec![0.9; 4], 1, params(1.0, false, None)),
        voice_no_fade(vec![0.9; 4], 1, params(1.0, false, None)),
    ];
    let mut out = [0.0; 8];
    mix_block(&mut v, 1.0, &mut out, 2);
    for s in out {
        assert!(s < 1.0);
        close(s, 1.8f32.tanh());
    }
}

#[test]
fn master_and_voice_volume_multiply() {
    let mut v = [voice_no_fade(vec![0.5; 4], 1, params(0.5, false, None))];
    let mut out = [0.0; 8];
    mix_block(&mut v, 0.4, &mut out, 2);
    close(out[0], 0.1f32.tanh());
    close(out[7], 0.1f32.tanh());
}

#[test]
fn loop_wraps_without_gaps_and_short_loop_under_one_buffer_fills_block() {
    // 3-frame loop in an 8-frame block, then across a block boundary.
    let mut v = [voice_no_fade(vec![0.1, 0.2, 0.3], 1, params(1.0, true, None))];
    let mut got = Vec::new();
    for _ in 0..2 {
        let mut out = [0.0; 8];
        mix_block(&mut v, 1.0, &mut out, 1);
        got.extend(out);
    }
    for (i, g) in got.iter().enumerate() {
        close(*g, (0.1 * ((i % 3) + 1) as f32).tanh());
    }
    assert!(!v[0].finished);
    // Longer than one scratch chunk: wraps continue across chunk boundaries.
    let frames = SCRATCH_FRAMES * 2 + 17;
    let mut out = vec![0.0; frames];
    let mut v = [voice_no_fade(vec![0.1, 0.2, 0.3], 1, params(1.0, true, None))];
    mix_block(&mut v, 1.0, &mut out, 1);
    for (i, g) in out.iter().enumerate() {
        close(*g, (0.1 * ((i % 3) + 1) as f32).tanh());
    }
}

#[test]
fn empty_looped_source_finishes_after_two_empty_wraps() {
    let src = VecSource::new(vec![], 1);
    let (reads, seeks) = (src.reads.clone(), src.seeks.clone());
    let mut v = [MixVoice::new(1, Box::new(src), params(1.0, true, None), 48000)];
    let mut out = [1.0; 16];
    mix_block(&mut v, 1.0, &mut out, 2);
    assert!(v[0].finished);
    assert_eq!(seeks.load(Ordering::Relaxed), 2);
    assert_eq!(reads.load(Ordering::Relaxed), 3);
    assert!(out.iter().all(|&s| s == 0.0));
}

#[test]
fn finished_voice_outputs_silence_and_sets_flag_only() {
    let src = VecSource::new(vec![0.5; 4], 1);
    let reads = src.reads.clone();
    let mut v = [MixVoice::new(1, Box::new(src), params(1.0, false, None), 48000)];
    v[0].fade_pos = v[0].fade_total;
    let mut out = [0.0; 12]; // 6 frames from a 4-frame source
    mix_block(&mut v, 1.0, &mut out, 2);
    assert!(v[0].finished);
    close(out[6], 0.5f32.tanh());
    close(out[7], 0.5f32.tanh());
    assert!(out[8..].iter().all(|&s| s == 0.0));
    // Later blocks are silent, the voice stays in the slice and its source is no longer read.
    let before = reads.load(Ordering::Relaxed);
    let mut out = [1.0; 12];
    mix_block(&mut v, 1.0, &mut out, 2);
    assert!(out.iter().all(|&s| s == 0.0));
    assert_eq!(reads.load(Ordering::Relaxed), before);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].source.cursor_frames(), 4);
}

#[test]
fn levels_peak_and_rms_for_channels_0_and_1() {
    // L alternates 0.5/0.0, R is constant 0.25; channels 2 and 3 carry copies and are not metered.
    let data = vec![0.5, 0.25, 0.0, 0.25, 0.5, 0.25, 0.0, 0.25];
    let mut v = [voice_no_fade(data.clone(), 2, params(1.0, false, Some(vec![0, 1, 2, 3])))];
    let mut out = [0.0; 16];
    let lv = mix_block(&mut v, 1.0, &mut out, 4);
    close(lv.peak_l, 0.5f32.tanh());
    close(lv.peak_r, 0.25f32.tanh());
    close(lv.rms_l, 0.5f32.tanh() / 2f32.sqrt());
    close(lv.rms_r, 0.25f32.tanh());
    // Mono output has no right channel.
    let mut v = [voice_no_fade(data, 2, params(1.0, false, None))];
    let mut out = [0.0; 4];
    let lv = mix_block(&mut v, 1.0, &mut out, 1);
    assert_eq!(lv.peak_r, 0.0);
    assert_eq!(lv.rms_r, 0.0);
    // Silence.
    let lv = mix_block(&mut [], 1.0, &mut [0.0; 8], 2);
    assert_eq!(lv, BlockLevels::default());
}

#[test]
fn lowpass_attenuates_above_cutoff_and_highpass_below() {
    let sr = 48000.0f32;
    let sine = |hz: f32| -> Vec<f32> {
        (0..9600).map(|i| (2.0 * std::f32::consts::PI * hz * i as f32 / sr).sin()).collect()
    };
    let ratio = |kind, hz: f32| {
        let mut f = Filter::new(kind, 4200.0, sr);
        let input = sine(hz);
        let output: Vec<f32> = input.iter().map(|&x| f.process(x)).collect();
        rms(&output[4800..]) / rms(&input[4800..])
    };
    assert!(ratio(FilterType::LowPass, 8000.0) < 0.5);
    assert!(ratio(FilterType::LowPass, 1000.0) > 0.95);
    assert!(ratio(FilterType::HighPass, 8000.0) > 0.9);
    assert!(ratio(FilterType::HighPass, 1000.0) < 0.5);
}

#[test]
fn filter_none_is_bit_exact_passthrough() {
    let mut f = Filter::new(FilterType::None, 1000.0, 48000.0);
    for x in [0.0f32, -0.0, 0.123456789, -1.0, 1e-30, f32::MAX] {
        assert_eq!(f.process(x).to_bits(), x.to_bits());
    }
}

#[test]
fn ten_voices_sum_in_one_block() {
    let mut v: Vec<MixVoice> = (0..10)
        .map(|i| {
            if i % 2 == 0 {
                voice_no_fade(vec![0.05; 64], 1, params(1.0, false, None))
            } else {
                voice_no_fade(vec![0.05; 128], 2, params(1.0, false, None))
            }
        })
        .collect();
    let mut out = [0.0; 128];
    let lv = mix_block(&mut v, 1.0, &mut out, 2);
    for s in out {
        close(s, 0.5f32.tanh());
    }
    close(lv.peak_l, 0.5f32.tanh());
    assert!(v.iter().all(|v| !v.finished));
}

#[test]
fn mixer_never_mutates_decoded_samples() {
    let data: Arc<[f32]> = (0..2000).map(|i| ((i as f32) * 0.37).sin() * 0.8).collect::<Vec<_>>().into();
    let before = hash(&data);
    assert_eq!(Arc::strong_count(&data), 1);
    let p = VoiceParams {
        volume: 0.5,
        looping: true,
        out_channels: Some(vec![1, 0]),
        filter_type: FilterType::LowPass,
        filter_freq: 2000.0,
        fade_in_frames: 0,
        fade_out_frames: 0,
    };
    // Fade-in is active (fresh voice), gain, filter and routing are all applied.
    let mut v = [MixVoice::new(1, Box::new(VecSource::shared(data.clone(), 2)), p, 48000)];
    assert_eq!(Arc::strong_count(&data), 2);
    let mut out = [0.0; 1500 * 2];
    for _ in 0..3 {
        mix_block(&mut v, 0.7, &mut out, 2);
    }
    assert_eq!(hash(&data), before);
    assert_eq!(Arc::strong_count(&data), 2);
    drop(v);
    assert_eq!(Arc::strong_count(&data), 1);
}

#[test]
fn mix_block_does_not_allocate() {
    let mut v = vec![
        voice(vec![0.3; 1000], 1, params(1.0, false, None)),
        voice(vec![0.2; 2000], 2, params(0.8, true, Some(vec![1, 0, 3]))),
        MixVoice::new(
            3,
            Box::new(VecSource::new(vec![0.1; 6 * 50], 6)),
            VoiceParams {
                volume: 1.0,
                looping: true,
                out_channels: None,
                filter_type: FilterType::HighPass,
                filter_freq: 300.0,
                fade_in_frames: 2000,
                fade_out_frames: 0,
            },
            48000,
        ),
        voice(vec![], 1, params(1.0, true, None)), // empty loop ends inside the call
        // A trimmed region with an automatic fade-out before its end, and a commanded fade-out.
        MixVoice::new(5, Box::new(Region::new(Box::new(VecSource::new(vec![0.4; 3000], 1)), 100, Some(1500))), VoiceParams { fade_out_frames: 600, ..params(1.0, false, None) }, 48000),
        voice(vec![0.3; 5000], 1, params(1.0, false, None)),
    ];
    v[5].fade_out(1200);
    let mut out = vec![0.0f32; 700 * 4];
    ALLOCS.with(|n| n.set(0));
    ARMED.with(|a| a.set(true));
    for _ in 0..4 {
        mix_block(&mut v, 0.9, &mut out, 4);
    }
    ARMED.with(|a| a.set(false));
    assert_eq!(ALLOCS.with(|n| n.get()), 0);
    assert!(v[3].finished);
    assert!(v[4].finished, "the trimmed region ended at 1500");
    assert!(v[5].finished, "the commanded fade-out finished the voice");
}

/// Like a stream whose decoder has only produced `avail` frames so far.
struct StarvedSource {
    data: Vec<f32>,
    cur: usize,
    avail: Arc<AtomicUsize>,
    seeks: Arc<AtomicUsize>,
}

impl Source for StarvedSource {
    fn read(&mut self, dst: &mut [f32], frames: usize) -> usize {
        let n = frames.min(self.avail.load(Ordering::Relaxed).min(self.data.len()) - self.cur);
        dst[..n].copy_from_slice(&self.data[self.cur..self.cur + n]);
        self.cur += n;
        n
    }
    fn cursor_frames(&self) -> usize {
        self.cur
    }
    fn seek(&mut self, frame: usize) {
        self.seeks.fetch_add(1, Ordering::Relaxed);
        self.cur = frame.min(self.data.len());
    }
    fn total_frames(&self) -> usize {
        self.data.len()
    }
    fn channels(&self) -> usize {
        1
    }
}

fn starved(looping: bool) -> (MixVoice, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let (avail, seeks) = (Arc::new(AtomicUsize::new(4)), Arc::new(AtomicUsize::new(0)));
    let src = StarvedSource { data: vec![0.5; 8], cur: 0, avail: avail.clone(), seeks: seeks.clone() };
    let mut v = MixVoice::new(1, Box::new(src), params(1.0, looping, None), 48000);
    v.fade_pos = v.fade_total;
    (v, avail, seeks)
}

#[test]
fn underrun_keeps_voice_and_pads_silence() {
    for looping in [false, true] {
        let (v, avail, seeks) = starved(looping);
        let mut v = [v];
        let mut out = [1.0; 6];
        mix_block(&mut v, 1.0, &mut out, 1);
        for s in &out[..4] {
            close(*s, 0.5f32.tanh());
        }
        assert_eq!(&out[4..], &[0.0, 0.0]);
        assert!(!v[0].finished, "underrun must not end the voice (looping={looping})");
        assert_eq!(seeks.load(Ordering::Relaxed), 0, "underrun must not rewind (looping={looping})");
        assert_eq!(v[0].source.cursor_frames(), 4);
        // Fully starved: a whole silent block, still alive.
        let mut out = [1.0; 6];
        mix_block(&mut v, 1.0, &mut out, 1);
        assert!(out.iter().all(|&s| s == 0.0));
        assert!(!v[0].finished);
        avail.store(8, Ordering::Relaxed);
    }
}

#[test]
fn underrun_voice_still_ends_at_the_real_end() {
    let (v, avail, _) = starved(false);
    let mut v = [v];
    mix_block(&mut v, 1.0, &mut [0.0; 6], 1);
    avail.store(8, Ordering::Relaxed);
    let mut out = [1.0; 6];
    mix_block(&mut v, 1.0, &mut out, 1);
    for s in &out[..4] {
        close(*s, 0.5f32.tanh());
    }
    assert_eq!(&out[4..], &[0.0, 0.0]);
    assert!(v[0].finished);
    // A loop at its real end wraps instead.
    let (v, avail, seeks) = starved(true);
    let mut v = [v];
    avail.store(8, Ordering::Relaxed);
    let mut out = [0.0; 12];
    mix_block(&mut v, 1.0, &mut out, 1);
    assert!(out.iter().all(|&s| (s - 0.5f32.tanh()).abs() < 1e-6));
    assert_eq!(seeks.load(Ordering::Relaxed), 1);
    assert!(!v[0].finished);
}

#[test]
fn mixer_never_mutates_decoded_samples_with_cached_source() {
    use padvibe_lib::audio::decode::Decoded;
    use padvibe_lib::audio::source::CachedSource;
    let samples: Arc<[f32]> = (0..4000).map(|i| ((i as f32) * 0.21).sin() * 0.9).collect::<Vec<_>>().into();
    let decoded = Arc::new(Decoded { samples: samples.clone(), channels: 2, sample_rate: 48000, frames: 2000 });
    let before = hash(&decoded.samples);
    let p = VoiceParams {
        volume: 0.6,
        looping: true,
        out_channels: Some(vec![1, 0, 2]),
        filter_type: FilterType::HighPass,
        filter_freq: 500.0,
        fade_in_frames: 0,
        fade_out_frames: 0,
    };
    let mut v = [MixVoice::new(1, Box::new(CachedSource::new(decoded.clone(), 48000)), p, 48000)];
    let mut out = vec![0.0; 1700 * 3];
    for _ in 0..4 {
        mix_block(&mut v, 0.8, &mut out, 3);
    }
    v[0].set_filter(FilterType::LowPass, 3000.0, 48000);
    v[0].seek(10);
    mix_block(&mut v, 0.8, &mut out, 3);
    assert_eq!(hash(&decoded.samples), before);
    assert_eq!(hash(&samples), before);
}

#[test]
fn set_filter_retunes_without_resetting_state_and_ignores_non_finite_cutoff() {
    // Changing only the cutoff keeps the filter state, so a steady input barely moves. (TDF-II state
    // is coefficient-dependent, so a small transient remains; a reset would jump by ~0.45 here.)
    let mk = |kind, hz| {
        let mut v = MixVoice::new(1, Box::new(VecSource::new(vec![0.5; 4000], 1)), VoiceParams {
            volume: 1.0,
            looping: false,
            out_channels: None,
            filter_type: kind,
            filter_freq: hz,
            fade_in_frames: 0,
            fade_out_frames: 0,
        }, 48000);
        v.fade_pos = v.fade_total;
        v
    };
    let mut v = [mk(FilterType::LowPass, 1000.0)];
    let mut out = [0.0; 2000];
    mix_block(&mut v, 1.0, &mut out, 1);
    let settled = out[1999];
    assert!((settled - 0.5f32.tanh()).abs() < 1e-4, "{settled}");
    v[0].set_filter(FilterType::LowPass, 2000.0, 48000);
    let mut out = [0.0; 4];
    mix_block(&mut v, 1.0, &mut out, 1);
    assert!((out[0] - settled).abs() < 0.01, "click after retune: {} vs {settled}", out[0]);
    // NaN cutoff: treated as no filter, never NaN audio.
    let mut v = [mk(FilterType::LowPass, f32::NAN)];
    let mut out = [0.0; 8];
    mix_block(&mut v, 1.0, &mut out, 1);
    assert!(out.iter().all(|s| (s - 0.5f32.tanh()).abs() < 1e-6));
    v[0].set_filter(FilterType::HighPass, f32::INFINITY, 48000);
    mix_block(&mut v, 1.0, &mut out, 1);
    assert!(out.iter().all(|s| (s - 0.5f32.tanh()).abs() < 1e-6));
}

#[test]
fn mirror_publishes_cursor_and_finished_from_mix_block() {
    let mut v = [voice(vec![0.1; 10], 1, params(1.0, false, None))];
    let m = v[0].mirror();
    assert_eq!((m.cursor_frames(), m.finished(), m.seeks_applied()), (0, false, 0));
    mix_block(&mut v, 1.0, &mut [0.0; 6], 1);
    assert_eq!((m.cursor_frames(), m.finished()), (6, false));
    mix_block(&mut v, 1.0, &mut [0.0; 6], 1);
    assert_eq!((m.cursor_frames(), m.finished()), (10, true));
    v[0].seek(3);
    assert_eq!((m.cursor_frames(), m.finished(), m.seeks_applied()), (3, false, 1));
    assert!(!v[0].finished);
}

#[test]
fn fade_in_waits_for_the_first_real_samples_after_an_underrun() {
    // 1 kHz: a 10-frame fade. The stream has nothing yet, so the first block is silent and the
    // fade must still start from zero when audio arrives (no click).
    let avail = Arc::new(AtomicUsize::new(0));
    let src = StarvedSource { data: vec![0.5; 40], cur: 0, avail: avail.clone(), seeks: Default::default() };
    let mut v = [MixVoice::new(1, Box::new(src), params(1.0, false, None), 1000)];
    let mut out = [1.0; 20];
    mix_block(&mut v, 1.0, &mut out, 1);
    assert!(out.iter().all(|&s| s == 0.0));
    assert_eq!(v[0].fade_pos, 0);
    avail.store(40, Ordering::Relaxed);
    let mut out = [0.0; 20];
    mix_block(&mut v, 1.0, &mut out, 1);
    for (i, s) in out.iter().enumerate() {
        close(*s, (0.5 * i.min(10) as f32 / 10.0).tanh());
    }
}

// ---- Gain smoothing ----

const SR: usize = 48000;
const MS10: usize = SR / 100;

/// A long constant-0.5 mono voice with its fade-in played out, at volume `vol`.
fn dc_voice(vol: f32) -> MixVoice {
    voice_no_fade(vec![0.5; SR * 4], 1, params(vol, false, None))
}

/// Mixes `frames` mono frames and returns the gain each sample was given (tanh undone, input 0.5).
fn gains(v: &mut [MixVoice], master: &mut Smoothed, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0; frames];
    mix_block_smoothed(v, master, &mut out, 1);
    out.iter().map(|s: &f32| s.atanh() / 0.5).collect()
}

fn max_step(g: &[f32], prev: f32) -> f32 {
    let mut p = prev;
    let mut m = 0.0f32;
    for &x in g {
        m = m.max((x - p).abs());
        p = x;
    }
    m
}

#[test]
fn gain_step_has_no_zipper() {
    let mut v = [dc_voice(0.0)];
    let mut master = Smoothed::new(1.0, SR as u32);
    gains(&mut v, &mut master, 256);
    v[0].volume.set_target(1.0);
    let g = gains(&mut v, &mut master, SR / 10); // 100 ms
    assert!(g.windows(2).all(|w| w[1] >= w[0] - 1e-6), "ramp must be monotonic");
    let limit = 1.5 / (0.010 * SR as f32);
    let step = max_step(&g, 0.0);
    assert!(step < limit, "largest step {step} >= {limit}");
    assert!(g[SR * 50 / 1000 - 1] >= 0.99, "99 % within 50 ms, got {}", g[SR * 50 / 1000 - 1]);
    assert!(g[0] > 0.0 && g[0] < 0.01, "starts the ramp at once, not with a jump: {}", g[0]);
}

#[test]
fn midi_staircase_is_smooth() {
    let delta = 1.0 / 127.0;
    let mut v = [dc_voice(0.0)];
    let mut master = Smoothed::new(1.0, SR as u32);
    gains(&mut v, &mut master, 256);
    let mut all = Vec::new();
    for k in 1..=127 {
        v[0].volume.set_target(k as f32 * delta);
        all.extend(gains(&mut v, &mut master, MS10));
    }
    all.extend(gains(&mut v, &mut master, SR / 2));
    assert!(all.windows(2).all(|w| w[1] >= w[0] - 1e-6), "staircase must ramp monotonically");
    let step = max_step(&all, 0.0);
    assert!(step < delta / 10.0, "largest sample step {step} vs one MIDI step {delta}");
    assert!((all.last().unwrap() - 1.0).abs() < 1e-4);
}

#[test]
fn new_voice_starts_at_target_gain() {
    let mut v = [dc_voice(0.5)];
    assert_eq!(v[0].volume.value(), 0.5);
    assert!(v[0].volume.settled());
    let mut master = Smoothed::new(1.0, SR as u32);
    let g = gains(&mut v, &mut master, 256);
    assert!(g.iter().all(|&x| (x - 0.5).abs() < 1e-5), "no ramp from silence: {:?}", &g[..4]);
    // With the 10 ms fade-in on top, a fresh voice is fade-limited, never volume-limited.
    let mut fresh = [voice(vec![0.5; 4800], 1, params(0.5, false, None))];
    let mut out = [0.0; 480];
    mix_block(&mut fresh, 1.0, &mut out, 1);
    close(out[240], (0.5f32 * 0.5 * (240.0 / 480.0)).tanh());
}

#[test]
fn master_volume_is_smoothed() {
    let mut v = [dc_voice(1.0)];
    let mut master = Smoothed::new(1.0, SR as u32);
    gains(&mut v, &mut master, 256);
    master.set_target(0.0);
    let g = gains(&mut v, &mut master, SR / 5); // 200 ms
    assert!(g.windows(2).all(|w| w[1] <= w[0] + 1e-6), "monotonic fall");
    assert!(max_step(&g, 1.0) < 1.5 / (0.010 * SR as f32));
    assert!(g[0] > 0.99, "no instant drop: {}", g[0]);
    assert!(g[SR * 50 / 1000 - 1] <= 0.01, "settles within 50 ms");
    assert_eq!(*g.last().unwrap(), 0.0);
}

#[test]
fn smoother_settled_fast_path_is_exact() {
    let mut v = [dc_voice(1.0)];
    let mut master = Smoothed::new(1.0, SR as u32);
    v[0].volume.set_target(0.3);
    master.set_target(0.8);
    for _ in 0..40 {
        gains(&mut v, &mut master, MS10);
    }
    assert!(v[0].volume.settled() && master.settled(), "{} {}", v[0].volume.value(), master.value());
    assert_eq!(v[0].volume.value().to_bits(), 0.3f32.to_bits());
    assert_eq!(master.value().to_bits(), 0.8f32.to_bits());
    let mut out = [0.0; 100];
    mix_block_smoothed(&mut v, &mut master, &mut out, 1);
    let want = ((0.5f32 * 0.3) * 0.8).tanh();
    for s in out {
        assert_eq!(s.to_bits(), want.to_bits(), "output equals input * gain exactly");
    }
}

#[test]
fn smoother_does_not_allocate() {
    let mut v = vec![dc_voice(1.0), voice_no_fade(vec![0.2; 2000], 2, params(0.5, true, None))];
    let mut master = Smoothed::new(1.0, SR as u32);
    let mut out = vec![0.0f32; 700 * 2];
    ALLOCS.with(|n| n.set(0));
    ARMED.with(|a| a.set(true));
    for i in 0..20 {
        v[0].volume.set_target(if i % 2 == 0 { 0.0 } else { 1.0 });
        v[1].volume.set_target((i % 5) as f32 / 4.0);
        master.set_target((i % 3) as f32 / 2.0);
        mix_block_smoothed(&mut v, &mut master, &mut out, 2);
    }
    ARMED.with(|a| a.set(false));
    assert_eq!(ALLOCS.with(|n| n.get()), 0);
}

// ---- fades and trim (pad features) ----

const DC: f32 = 0.01;

/// Per-frame voice gain recovered from a DC source of level `DC` (undoes the bus `tanh`).
fn mixed_gains(v: &mut [MixVoice], frames: usize, block: usize) -> Vec<f32> {
    let mut g = Vec::new();
    let mut left = frames;
    while left > 0 {
        let n = block.min(left);
        let mut out = vec![0.0; n * 2];
        mix_block(v, 1.0, &mut out, 2);
        g.extend(out.chunks(2).map(|f| f[0].atanh() / DC));
        left -= n;
    }
    g
}

fn dc_at(rate: u32, frames: usize, p: VoiceParams) -> MixVoice {
    MixVoice::new(1, Box::new(VecSource::new(vec![DC; frames], 1)), p, rate)
}

fn near(a: f32, b: f32, what: &str) {
    assert!((a - b).abs() < 2e-3, "{what}: {a} != {b}");
}

#[test]
fn fade_in_is_equal_power_and_continuous_across_blocks() {
    // 1 kHz: anti-click is 10 frames, the fade-in 100. 7-frame blocks cross block boundaries.
    let mut v = [dc_at(1000, 300, VoiceParams { fade_in_frames: 100, ..params(1.0, false, None) })];
    let g = mixed_gains(&mut v, 200, 7);
    assert_eq!(g[0], 0.0);
    for k in 1..200 {
        let want = (k as f32 / 10.0).min(1.0).min((k as f32 / 100.0).min(1.0).sqrt());
        near(g[k], want, &format!("frame {k}"));
        assert!(g[k] >= g[k - 1] - 1e-6, "monotonic at {k}");
    }
    near(g[100], 1.0, "end of fade-in");
}

#[test]
fn short_fade_in_leaves_the_10ms_linear_anti_click() {
    let mut v = [dc_at(1000, 100, VoiceParams { fade_in_frames: 5, ..params(1.0, false, None) })];
    let g = mixed_gains(&mut v, 30, 7);
    for k in 0..30 {
        near(g[k], (k as f32 / 10.0).min(1.0), &format!("frame {k}"));
    }
}

#[test]
fn automatic_fade_out_before_region_end_and_none_when_looping() {
    let region = || Box::new(Region::new(Box::new(VecSource::new(vec![DC; 300], 1)), 50, Some(250)));
    let p = VoiceParams { fade_out_frames: 40, ..params(1.0, false, None) };
    let mut v = [MixVoice::new(1, region(), p.clone(), 1000)];
    v[0].fade_pos = v[0].fade_total;
    let g = mixed_gains(&mut v, 260, 7);
    // Region [50, 250): 200 frames; the fade starts 40 frames before the end.
    for k in 0..200 {
        let want = if k < 160 { 1.0 } else { ((200 - k) as f32 / 40.0).sqrt() };
        near(g[k], want, &format!("frame {k}"));
        if k > 0 {
            assert!(g[k] <= g[k - 1] + 1e-6, "monotonic at {k}");
        }
    }
    assert!(g[200..].iter().all(|x| *x == 0.0), "silent after the region end");
    assert!(v[0].finished);
    assert_eq!(v[0].mirror().cursor_frames(), 250);

    let mut l = [MixVoice::new(1, region(), VoiceParams { looping: true, ..p }, 1000)];
    l[0].fade_pos = l[0].fade_total;
    let g = mixed_gains(&mut l, 500, 7);
    assert!(g.iter().all(|x| (x - 1.0).abs() < 1e-3), "a looping voice is never faded out");
    assert!(!l[0].finished);
}

#[test]
fn commanded_fade_out_ramps_to_zero_then_finishes() {
    let mut v = [dc_at(1000, 1000, params(1.0, false, None))];
    v[0].fade_pos = v[0].fade_total;
    mixed_gains(&mut v, 10, 7);
    v[0].fade_out(40);
    let g = mixed_gains(&mut v, 60, 7);
    for k in 0..40 {
        near(g[k], ((40 - k) as f32 / 40.0).sqrt(), &format!("frame {k}"));
        if k > 0 {
            assert!(g[k] <= g[k - 1] + 1e-6);
        }
    }
    assert!(g[40..].iter().all(|x| *x == 0.0));
    assert!(v[0].finished);
    // A seek does not revive a voice that faded out.
    v[0].seek(0);
    assert!(v[0].finished);
}

#[test]
fn repeated_fade_out_never_lengthens_and_shortening_is_continuous() {
    let fresh = || {
        let mut v = [dc_at(1000, 1000, params(1.0, false, None))];
        v[0].fade_pos = v[0].fade_total;
        v
    };
    // Longer second fade: ignored, the voice finishes on the first schedule (40 frames).
    let mut v = fresh();
    v[0].fade_out(40);
    mixed_gains(&mut v, 10, 7);
    v[0].fade_out(1000);
    let g = mixed_gains(&mut v, 40, 7);
    assert!(g[30..].iter().all(|x| *x == 0.0), "{:?}", &g[28..32]);
    assert!(v[0].finished);
    // Shorter second fade: continues from the current gain and ends sooner.
    let mut v = fresh();
    v[0].fade_out(40);
    let before = mixed_gains(&mut v, 10, 7);
    v[0].fade_out(10);
    let g = mixed_gains(&mut v, 20, 7);
    let g0 = (30.0f32 / 40.0).sqrt();
    assert!(before[9] >= g[0] && (before[9] - g[0]).abs() < 0.03, "no jump: {} -> {}", before[9], g[0]);
    for k in 0..10 {
        near(g[k], g0 * ((10 - k) as f32 / 10.0).sqrt(), &format!("frame {k}"));
    }
    assert!(g[10..].iter().all(|x| *x == 0.0));
}

#[test]
fn equal_power_crossfade_keeps_constant_power() {
    let n = 1000;
    let mut a = [dc_at(1000, 5000, params(1.0, false, None))];
    a[0].fade_pos = a[0].fade_total;
    a[0].fade_out(n);
    let mut b = [dc_at(1000, 5000, VoiceParams { fade_in_frames: n, ..params(1.0, false, None) })];
    let (ga, gb) = (mixed_gains(&mut a, n, 64), mixed_gains(&mut b, n, 64));
    for k in 1..n {
        let power = ga[k] * ga[k] + gb[k] * gb[k];
        let db = 10.0 * power.log10();
        assert!(db.abs() <= 0.5, "frame {k}: {db} dB ({} {})", ga[k], gb[k]);
    }
}

#[test]
fn region_loops_inside_trim_and_reports_absolute_cursor() {
    let data: Vec<f32> = (0..100).map(|i| i as f32 / 1000.0).collect();
    let src = CachedSource::new(Arc::new(padvibe_lib::audio::decode::Decoded { samples: data.into(), channels: 1, sample_rate: 1000, frames: 100 }), 1000);
    let mut v = [MixVoice::new(1, Box::new(Region::new(Box::new(src), 10, Some(20))), params(1.0, true, None), 1000)];
    v[0].fade_pos = v[0].fade_total;
    assert_eq!(v[0].mirror().cursor_frames(), 10);
    let mut out = [0.0; 25 * 2];
    mix_block(&mut v, 1.0, &mut out, 2);
    let got: Vec<f32> = out.chunks(2).map(|f| (f[0].atanh() * 1000.0).round()).collect();
    let want: Vec<f32> = (0..25).map(|k| (10 + k % 10) as f32).collect();
    assert_eq!(got, want);
    assert_eq!(v[0].mirror().cursor_frames(), 15);
}
