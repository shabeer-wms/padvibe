use padvibe_lib::audio::cache::StreamInfo;
use padvibe_lib::audio::decode::Decoded;
use padvibe_lib::audio::mixer::Source;
use padvibe_lib::audio::source::CachedSource;
use padvibe_lib::audio::stream_source::StreamSource;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn decoded(channels: u16, rate: u32, frames: usize, f: impl Fn(usize, u16) -> f32) -> Arc<Decoded> {
    let samples: Vec<f32> = (0..frames).flat_map(|i| (0..channels).map(|c| f(i, c)).collect::<Vec<_>>()).collect();
    Arc::new(Decoded { samples: samples.into(), channels, sample_rate: rate, frames })
}

fn sine(rate: u32, frames: usize) -> Arc<Decoded> {
    decoded(1, rate, frames, |i, _| 0.5 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / rate as f32).sin())
}

#[test]
fn cached_source_reads_all_frames_then_zero() {
    let mut s = CachedSource::new(decoded(2, 44100, 1000, |i, c| i as f32 + c as f32 * 0.5), 44100);
    let mut buf = vec![0.0; 600 * 2];
    assert_eq!(s.read(&mut buf, 600), 600);
    assert_eq!(&buf[..4], &[0.0, 0.5, 1.0, 1.5]);
    assert_eq!(s.read(&mut buf, 600), 400);
    assert_eq!(buf[2 * 399], 999.0);
    assert_eq!(s.read(&mut buf, 600), 0);
    assert_eq!((s.channels(), s.total_frames()), (2, 1000));
}

#[test]
fn seek_clamps_to_zero_and_total_frames() {
    let mut s = CachedSource::new(decoded(1, 8000, 100, |i, _| i as f32), 8000);
    let mut buf = [0.0; 10];
    s.seek(usize::MAX);
    assert_eq!(s.cursor_frames(), 100);
    assert_eq!(s.read(&mut buf, 10), 0);
    s.seek(0);
    assert_eq!(s.cursor_frames(), 0);
    assert_eq!(s.read(&mut buf, 3), 3);
    s.seek(95);
    assert_eq!(s.read(&mut buf, 10), 5);
    assert_eq!(buf[0], 95.0);
}

#[test]
fn resample_96k_to_44k_keeps_duration_within_one_ms() {
    let mut s = CachedSource::new(sine(96000, 96000 * 2), 44100);
    let total = s.total_frames();
    assert!((total as i64 - 88200).abs() <= 44, "total {total}");
    let mut all = vec![0.0; total];
    assert_eq!(s.read(&mut all, total), total);
    assert_eq!(s.read(&mut all, 1), 0);
    // Delay is trimmed and the tone survives: compare with a 440 Hz sine at the device rate.
    for i in [5000usize, 20000, 60000, 85000] {
        let want = 0.5 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 44100.0).sin();
        assert!((all[i] - want).abs() < 0.02, "frame {i}: {} vs {want}", all[i]);
    }
}

#[test]
fn cursor_reports_frames_in_device_rate() {
    let mut s = CachedSource::new(sine(44100, 1000), 22050);
    assert_eq!(s.total_frames(), 500);
    let mut buf = [0.0; 100];
    assert_eq!(s.read(&mut buf, 100), 100);
    assert_eq!(s.cursor_frames(), 100);
    s.seek(250);
    assert_eq!(s.cursor_frames(), 250);
    assert_eq!(s.read(&mut buf, 100), 100);
    assert_eq!(s.cursor_frames(), 350);
}

// ---- streaming ----

/// Mono f32 wav whose sample at frame i is `i / 100000`.
fn ramp_wav(dir: &Path, rate: u32, frames: usize) -> StreamInfo {
    let path = dir.join("ramp.wav");
    let spec = hound::WavSpec { channels: 1, sample_rate: rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(&path, spec).unwrap();
    for i in 0..frames {
        w.write_sample(i as f32 / 100000.0).unwrap();
    }
    w.finalize().unwrap();
    StreamInfo { path, channels: 1, sample_rate: rate, frames }
}

/// Reads until at least one frame arrives (the decoder thread runs asynchronously).
fn read_some(s: &mut StreamSource, buf: &mut [f32]) -> usize {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let n = s.read(buf, buf.len());
        if n > 0 {
            return n;
        }
        assert!(Instant::now() < deadline, "decoder produced nothing");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn stream_source_underrun_returns_short_read_never_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = StreamSource::open_paused(ramp_wav(dir.path(), 8000, 4000), 8000, 1024).unwrap();
    let mut buf = [0.0; 256];
    let t = Instant::now();
    assert_eq!(s.read(&mut buf, 256), 0);
    assert!(t.elapsed() < Duration::from_millis(100));
    s.resume();
    let n = read_some(&mut s, &mut buf);
    assert!(n > 0 && n <= 256);
    assert_eq!(buf[0], 0.0);
    assert_eq!(s.cursor_frames(), n);
    assert_eq!(s.total_frames(), 4000);
}

#[test]
fn stream_source_seek_restarts_decoder_at_frame() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = StreamSource::open(ramp_wav(dir.path(), 8000, 20000), 8000, 512).unwrap();
    let mut buf = [0.0; 64];
    read_some(&mut s, &mut buf); // the ring is now full of frames before the seek point
    s.seek(12345);
    assert_eq!(s.cursor_frames(), 12345);
    let n = read_some(&mut s, &mut buf);
    assert_eq!(buf[0], 12345.0 / 100000.0);
    assert_eq!(buf[n - 1], (12345 + n - 1) as f32 / 100000.0);
    assert_eq!(s.cursor_frames(), 12345 + n);
    s.seek(0);
    read_some(&mut s, &mut buf);
    assert_eq!(buf[0], 0.0);
    s.seek(usize::MAX);
    assert_eq!(s.cursor_frames(), 20000);
    assert_eq!(s.read(&mut buf, 64), 0);
}

#[test]
fn stream_source_resamples_to_device_rate() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = StreamSource::open(ramp_wav(dir.path(), 22050, 11025), 44100, 4096).unwrap();
    assert_eq!(s.total_frames(), 22050);
    let (mut buf, mut got) = ([0.0; 1000], 0);
    let deadline = Instant::now() + Duration::from_secs(5);
    while got < 22050 {
        got += s.read(&mut buf, 1000);
        assert!(Instant::now() < deadline, "stalled at {got}");
    }
    assert_eq!(s.cursor_frames(), 22050);
}

#[test]
fn stream_source_drop_stops_decoder_thread() {
    let dir = tempfile::tempdir().unwrap();
    // Tiny ring: the decoder is blocked on a full ring when dropped.
    let s = StreamSource::open(ramp_wav(dir.path(), 8000, 20000), 8000, 16).unwrap();
    let alive = s.decoder_liveness();
    assert!(alive.upgrade().is_some());
    let t = Instant::now();
    drop(s);
    assert!(t.elapsed() < Duration::from_secs(2));
    assert!(alive.upgrade().is_none(), "decoder thread still holds its state");
}
