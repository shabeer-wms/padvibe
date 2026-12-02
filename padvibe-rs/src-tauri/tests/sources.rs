use padvibe_lib::audio::cache::StreamInfo;
use padvibe_lib::audio::decode::Decoded;
use padvibe_lib::audio::mixer::Source;
use padvibe_lib::audio::source::{CachedSource, Region};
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

// ---- end of stream and abort ----

/// Reads until the stream reports the end: `read` is 0 and `cursor >= total`. Returns the frames read.
fn drain_to_end(s: &mut StreamSource) -> Vec<f32> {
    let (mut all, mut buf) = (Vec::new(), [0.0; 256]);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let n = s.read(&mut buf, 256);
        all.extend_from_slice(&buf[..n]);
        if n == 0 && s.cursor_frames() >= s.total_frames() {
            return all;
        }
        assert!(Instant::now() < deadline, "never ended: cursor {} total {}", s.cursor_frames(), s.total_frames());
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn ramp_samples(from: usize, to: usize) -> Vec<f32> {
    (from..to).map(|i| i as f32 / 100000.0).collect()
}

#[test]
fn truncated_file_ends_the_stream_at_the_frames_it_has() {
    let dir = tempfile::tempdir().unwrap();
    let info = ramp_wav(dir.path(), 8000, 8000);
    let len = std::fs::metadata(&info.path).unwrap().len();
    std::fs::OpenOptions::new().write(true).open(&info.path).unwrap().set_len(44 + (len - 44) / 2).unwrap();
    let mut s = StreamSource::open(info, 8000, 1024).unwrap();
    assert_eq!(s.total_frames(), 8000);
    let got = drain_to_end(&mut s);
    assert!(got.len() > 0 && got.len() < 8000, "got {}", got.len());
    assert_eq!(got, ramp_samples(0, got.len()));
    assert_eq!((s.cursor_frames(), s.total_frames()), (got.len(), got.len()));
    assert_eq!(s.read(&mut [0.0; 16], 16), 0);
}

#[test]
fn header_claiming_too_many_frames_ends_the_stream_resampled_too() {
    let dir = tempfile::tempdir().unwrap();
    for device_rate in [8000, 16000] {
        let mut info = ramp_wav(dir.path(), 8000, 4000);
        info.frames = 6000;
        let mut s = StreamSource::open(info, device_rate, 1024).unwrap();
        let got = drain_to_end(&mut s);
        assert_eq!(got.len(), 4000 * device_rate as usize / 8000);
        assert_eq!((s.cursor_frames(), s.total_frames()), (got.len(), got.len()));
    }
}

#[test]
fn decode_failure_ends_the_stream_empty() {
    let dir = tempfile::tempdir().unwrap();
    let info = ramp_wav(dir.path(), 8000, 4000);
    let path = info.path.clone();
    let mut s = StreamSource::open_paused(info, 8000, 1024).unwrap();
    std::fs::remove_file(path).unwrap(); // the decoder cannot open it once resumed
    s.resume();
    assert!(drain_to_end(&mut s).is_empty());
    assert_eq!((s.cursor_frames(), s.total_frames()), (0, 0));
}

#[test]
fn underrun_is_not_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let mut info = ramp_wav(dir.path(), 8000, 4000);
    info.frames = 6000; // would end short, but only once the decoder has run
    let mut s = StreamSource::open_paused(info, 8000, 1024).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(s.read(&mut [0.0; 64], 64), 0);
    assert!(s.cursor_frames() < s.total_frames());
    assert_eq!(s.total_frames(), 6000);
    s.resume();
    assert_eq!(drain_to_end(&mut s).len(), 4000);
}

#[test]
fn seek_after_the_end_restarts_the_stream() {
    let dir = tempfile::tempdir().unwrap();
    let mut info = ramp_wav(dir.path(), 8000, 4000);
    info.frames = 6000;
    let mut s = StreamSource::open(info, 8000, 1024).unwrap();
    assert_eq!(drain_to_end(&mut s).len(), 4000);
    s.seek(1000);
    assert!(s.cursor_frames() < s.total_frames(), "the ended state must not outlive the seek");
    assert_eq!(drain_to_end(&mut s), ramp_samples(1000, 4000));
    s.seek(5000); // past the real end: nothing to play, but it still ends
    assert!(drain_to_end(&mut s).is_empty());
    assert!(s.cursor_frames() >= s.total_frames());
    s.seek(0);
    assert_eq!(drain_to_end(&mut s), ramp_samples(0, 4000));
}

/// A big mono file whose skip phase takes seconds, resampled so the decoder has real work to do.
fn big_file(dir: &Path) -> StreamInfo {
    ramp_wav(dir, 48000, 48000 * 120)
}

/// Keeps polling `read` (it acknowledges a seek) while the decoder runs its skip.
fn poll_reads(s: &mut StreamSource, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        assert_eq!(s.read(&mut [0.0; 64], 64), 0, "deep seek target cannot have data yet");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn drop_during_seek_skip_returns_promptly() {
    let dir = tempfile::tempdir().unwrap();
    let info = big_file(dir.path());
    let near_end = scaled_total(&info, 44100) - 1000;
    let mut s = StreamSource::open(info, 44100, 1024).unwrap();
    s.seek(near_end);
    poll_reads(&mut s, 200);
    let t = Instant::now();
    drop(s);
    assert!(t.elapsed() < Duration::from_millis(500), "drop took {:?}", t.elapsed());
}

#[test]
fn newer_seek_preempts_an_in_flight_skip() {
    let dir = tempfile::tempdir().unwrap();
    let info = big_file(dir.path());
    let near_end = scaled_total(&info, 44100) - 1000;
    let mut s = StreamSource::open(info, 44100, 1024).unwrap();
    s.seek(near_end);
    poll_reads(&mut s, 200);
    s.seek(0);
    let t = Instant::now();
    let mut buf = [0.0; 64];
    read_some(&mut s, &mut buf);
    assert!(buf[0].abs() < 0.001, "got stale audio {}", buf[0]); // the ramp starts at 0
    assert!(t.elapsed() < Duration::from_millis(500), "seek took {:?}", t.elapsed());
}

fn scaled_total(info: &StreamInfo, device_rate: u32) -> usize {
    (info.frames as u64 * device_rate as u64 / info.sample_rate as u64) as usize
}

// ---- trim regions ----

#[test]
fn region_over_cached_source_reads_only_the_trim_with_absolute_cursor() {
    let inner = CachedSource::new(decoded(1, 8000, 100, |i, _| i as f32), 8000);
    let mut s = Region::new(Box::new(inner), 10, Some(20));
    assert_eq!((s.cursor_frames(), s.total_frames(), s.channels()), (10, 20, 1));
    let mut buf = [0.0; 15];
    assert_eq!(s.read(&mut buf, 15), 10, "ends exactly at the region end");
    assert_eq!(&buf[..10], &[10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0, 18.0, 19.0]);
    assert_eq!(s.read(&mut buf, 15), 0);
    assert_eq!(s.cursor_frames(), 20);
    s.seek(0);
    assert_eq!(s.cursor_frames(), 10, "seeks clamp to the region start");
    s.seek(usize::MAX);
    assert_eq!(s.cursor_frames(), 20, "and to its end");
    s.seek(15);
    assert_eq!(s.read(&mut buf, 15), 5);
    assert_eq!(buf[0], 15.0);
    // No end: the file's end; an end past the file or before the start is clamped.
    let all = Region::new(Box::new(CachedSource::new(decoded(1, 8000, 100, |i, _| i as f32), 8000)), 30, None);
    assert_eq!((all.cursor_frames(), all.total_frames()), (30, 100));
    let past = Region::new(Box::new(CachedSource::new(decoded(1, 8000, 100, |i, _| i as f32), 8000)), 30, Some(500));
    assert_eq!(past.total_frames(), 100);
    let mut empty = Region::new(Box::new(CachedSource::new(decoded(1, 8000, 100, |i, _| i as f32), 8000)), 30, Some(10));
    assert_eq!((empty.cursor_frames(), empty.total_frames()), (30, 30));
    assert_eq!(empty.read(&mut buf, 15), 0);
}

#[test]
fn region_over_stream_ends_exactly_and_underrun_is_not_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let inner = Box::new(StreamSource::open_paused(ramp_wav(dir.path(), 8000, 8000), 8000, 1024).unwrap());
    // The boxed stream does not move; this lets the test resume its decoder through the region.
    let ctl: *const StreamSource = &*inner;
    let mut s = Region::new(inner, 1000, Some(3000));
    assert_eq!((s.cursor_frames(), s.total_frames()), (1000, 3000));
    // Decoder paused: a short read before the region end is an underrun (cursor < total).
    assert_eq!(s.read(&mut [0.0; 64], 64), 0);
    assert!(s.cursor_frames() < s.total_frames());
    unsafe { (*ctl).resume() };
    let (mut all, mut buf) = (Vec::new(), [0.0; 256]);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let n = s.read(&mut buf, 256);
        all.extend_from_slice(&buf[..n]);
        if n == 0 && s.cursor_frames() >= s.total_frames() {
            break;
        }
        assert!(Instant::now() < deadline, "never ended: {}", s.cursor_frames());
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(all, ramp_samples(1000, 3000));
    assert_eq!(s.cursor_frames(), 3000);
    // Loop rewind inside the region.
    s.seek(0);
    assert_eq!(s.cursor_frames(), 1000);
    let deadline = Instant::now() + Duration::from_secs(5);
    let n = loop {
        let n = s.read(&mut buf, 256);
        if n > 0 {
            break n;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(&buf[..n], &ramp_samples(1000, 1000 + n)[..]);
}
