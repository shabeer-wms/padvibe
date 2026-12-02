use padvibe_lib::audio::cache::{AudioCache, Loaded};
use padvibe_lib::audio::decode::{decode_file, probe_info, Decoded, DecodeError};
use padvibe_lib::audio::waveform::waveform;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/audio").join(name)
}

/// 32-bit float wav, sample = f(frame, channel).
fn write_wav(path: &Path, channels: u16, rate: u32, frames: usize, f: impl Fn(usize, u16) -> f32) {
    let spec = hound::WavSpec {
        channels,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..frames {
        for c in 0..channels {
            w.write_sample(f(i, c)).unwrap();
        }
    }
    w.finalize().unwrap();
}

fn sine_wav(path: &Path, frames: usize) {
    write_wav(path, 1, 8000, frames, |i, _| (i as f32 * 0.1).sin() * 0.5);
}

#[test]
fn decodes_wav_flac_ogg_mp3_to_f32() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("t.wav");
    write_wav(&wav, 2, 44100, 1000, |i, c| if c == 0 { i as f32 / 1000.0 } else { -0.5 });
    let d = decode_file(&wav).unwrap();
    assert_eq!((d.channels, d.sample_rate, d.frames), (2, 44100, 1000));
    assert_eq!(d.samples.len(), 2000);
    assert!((d.samples[2 * 500] - 0.5).abs() < 1e-6);
    assert!((d.samples[2 * 500 + 1] + 0.5).abs() < 1e-6);

    for name in ["tone.flac", "tone.ogg", "tone.mp3", "tone_noxing.mp3"] {
        let d = decode_file(&fixture(name)).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!((d.channels, d.sample_rate), (2, 44100), "{name}");
        // 0.25 s; lossy codecs add or trim a little padding.
        assert!(d.frames > 10_000 && d.frames < 13_500, "{name}: {} frames", d.frames);
        assert_eq!(d.samples.len(), d.frames * 2, "{name}");
        assert!(d.samples.iter().any(|s| s.abs() > 0.01), "{name} is silent");
        assert!(d.samples.iter().all(|s| s.is_finite()), "{name}");
    }
}

#[test]
fn probe_reports_info_without_decoding() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("t.wav");
    write_wav(&wav, 2, 22050, 500, |_, _| 0.1);
    assert_eq!(probe_info(&wav).unwrap(), (2, 22050, Some(500)));
    let (ch, rate, _) = probe_info(&fixture("tone_noxing.mp3")).unwrap();
    assert_eq!((ch, rate), (2, 44100));
}

#[test]
fn corrupt_file_is_error_not_panic() {
    let dir = tempfile::tempdir().unwrap();
    for ext in ["wav", "flac", "ogg", "mp3"] {
        let p = dir.path().join(format!("junk.{ext}"));
        std::fs::write(&p, (0..4096u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect::<Vec<_>>()).unwrap();
        assert!(matches!(decode_file(&p), Err(DecodeError::Corrupt(_))), "{ext}");
        assert!(probe_info(&p).is_err(), "{ext}");
        assert!(waveform(&p, 100).is_err(), "{ext}");
    }
    // Truncated real file: error or a short decode, never a panic.
    let full = std::fs::read(fixture("tone.flac")).unwrap();
    let p = dir.path().join("cut.flac");
    std::fs::write(&p, &full[..full.len() / 2]).unwrap();
    let _ = decode_file(&p);
    // Header only.
    let wav = dir.path().join("hdr.wav");
    write_wav(&wav, 1, 8000, 100, |_, _| 0.1);
    let bytes = std::fs::read(&wav).unwrap();
    let p = dir.path().join("hdr_only.wav");
    std::fs::write(&p, &bytes[..44]).unwrap();
    assert!(decode_file(&p).is_err());
    // Missing file.
    assert!(matches!(decode_file(&dir.path().join("nope/x.wav")), Err(DecodeError::Io(_))));
}

#[test]
fn zero_length_file_is_empty_error() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("empty.wav");
    std::fs::write(&p, b"").unwrap();
    assert!(matches!(decode_file(&p), Err(DecodeError::Empty)));
    assert!(matches!(probe_info(&p), Err(DecodeError::Empty)));
    assert!(matches!(waveform(&p, 100), Err(DecodeError::Empty)));
}

#[test]
fn unsupported_extension_is_unsupported() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("t.wav");
    sine_wav(&wav, 100);
    for name in ["t.txt", "t.m4a", "t", "t.aiff"] {
        let p = dir.path().join(name);
        std::fs::copy(&wav, &p).unwrap();
        assert!(matches!(decode_file(&p), Err(DecodeError::Unsupported)), "{name}");
    }
    // Upper-case extension is fine.
    let p = dir.path().join("LOUD.WAV");
    std::fs::copy(&wav, &p).unwrap();
    assert!(decode_file(&p).is_ok());
}

#[test]
fn path_with_spaces_and_unicode_decodes() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("my sounds ♪").join("日本語 folder");
    std::fs::create_dir_all(&sub).unwrap();
    let p = sub.join("kick  drum é№.wav");
    sine_wav(&p, 200);
    assert_eq!(decode_file(&p).unwrap().frames, 200);
    let mut cache = AudioCache::new(1 << 20, 1 << 20);
    assert!(matches!(cache.get_or_load(&p).unwrap(), Loaded::Cached(_)));
    assert_eq!(waveform(&p, 10).unwrap().0.len(), 10);
}

#[test]
fn mono_and_8_channel_report_channels() {
    let dir = tempfile::tempdir().unwrap();
    for ch in [1u16, 2, 6, 8] {
        let p = dir.path().join(format!("c{ch}.wav"));
        write_wav(&p, ch, 48000, 300, |i, c| (c as f32 + 1.0) * 0.1 + i as f32 * 1e-4);
        let d = decode_file(&p).unwrap();
        assert_eq!((d.channels, d.frames), (ch, 300), "{ch}ch");
        assert_eq!(d.samples.len(), 300 * ch as usize);
        // Interleaving: frame 0 holds channel values 0.1, 0.2, ...
        for c in 0..ch as usize {
            assert!((d.samples[c] - (c as f32 + 1.0) * 0.1).abs() < 1e-6, "{ch}ch ch{c}");
        }
    }
}

fn loaded(cache: &mut AudioCache, p: &Path) -> Arc<Decoded> {
    match cache.get_or_load(p).unwrap() {
        Loaded::Cached(d) => d,
        Loaded::Stream(_) => panic!("unexpected stream"),
    }
}

#[test]
fn cache_hits_return_same_arc() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a.wav");
    sine_wav(&p, 500);
    let mut cache = AudioCache::new(1 << 20, 1 << 20);
    let a = loaded(&mut cache, &p);
    let b = loaded(&mut cache, &p);
    assert!(Arc::ptr_eq(&a, &b));
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.total_bytes(), 500 * 4);
}

#[test]
fn cache_invalidates_on_mtime_or_size_change() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a.wav");
    sine_wav(&p, 500);
    let mut cache = AudioCache::new(1 << 20, 1 << 20);
    let a = loaded(&mut cache, &p);

    // Size change.
    sine_wav(&p, 800);
    let b = loaded(&mut cache, &p);
    assert!(!Arc::ptr_eq(&a, &b));
    assert_eq!(b.frames, 800);
    assert_eq!(cache.total_bytes(), 800 * 4);

    // Same size, newer mtime.
    sine_wav(&p, 800);
    let f = std::fs::File::options().write(true).open(&p).unwrap();
    f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
    drop(f);
    let c = loaded(&mut cache, &p);
    assert!(!Arc::ptr_eq(&b, &c));
    assert_eq!(cache.len(), 1);
}

#[test]
fn cache_evicts_lru_over_budget_but_keeps_one_entry() {
    let dir = tempfile::tempdir().unwrap();
    let mk = |n: &str| {
        let p = dir.path().join(n);
        sine_wav(&p, 1000); // 4000 bytes decoded
        p
    };
    let (a, b, c) = (mk("a.wav"), mk("b.wav"), mk("c.wav"));
    let mut cache = AudioCache::new(8500, 1 << 20); // room for two
    let a1 = loaded(&mut cache, &a);
    let b1 = loaded(&mut cache, &b);
    let _ = loaded(&mut cache, &a); // a is now more recent than b
    let c1 = loaded(&mut cache, &c); // evicts b
    assert_eq!(cache.len(), 2);
    assert_eq!(cache.total_bytes(), 8000);
    assert!(Arc::ptr_eq(&a1, &loaded(&mut cache, &a)));
    assert!(Arc::ptr_eq(&c1, &loaded(&mut cache, &c)));
    assert!(!Arc::ptr_eq(&b1, &loaded(&mut cache, &b)));

    // A budget smaller than one file still keeps the newest entry.
    let mut tiny = AudioCache::new(10, 1 << 20);
    let _ = loaded(&mut tiny, &a);
    assert_eq!(tiny.len(), 1);
    let _ = loaded(&mut tiny, &b);
    assert_eq!(tiny.len(), 1);
    assert_eq!(tiny.total_bytes(), 4000);

    // Explicit evict.
    tiny.evict(&b);
    assert_eq!((tiny.len(), tiny.total_bytes()), (0, 0));
    tiny.evict(&b); // unknown path is a no-op
}

#[test]
fn over_threshold_returns_stream_and_is_not_cached() {
    let dir = tempfile::tempdir().unwrap();
    let big = dir.path().join("big.wav");
    sine_wav(&big, 1000); // 4000 bytes > 1 KB
    let small = dir.path().join("small.wav");
    sine_wav(&small, 200); // 800 bytes
    let mut cache = AudioCache::new(1 << 20, 1024);
    match cache.get_or_load(&big).unwrap() {
        Loaded::Stream(s) => {
            assert_eq!((s.channels, s.sample_rate, s.frames), (1, 8000, 1000));
            assert_eq!(s.path, big);
        }
        Loaded::Cached(_) => panic!("should stream"),
    }
    assert_eq!(cache.len(), 0);
    assert!(matches!(cache.get_or_load(&small).unwrap(), Loaded::Cached(_)));

    // Unknown frame count (mp3 without a Xing header): decode, then stream
    // once the running size passes the threshold, with the real frame count.
    let mut cache = AudioCache::new(1 << 20, 4096);
    match cache.get_or_load(&fixture("tone_noxing.mp3")).unwrap() {
        Loaded::Stream(s) => assert!(s.frames > 10_000, "{}", s.frames),
        Loaded::Cached(_) => panic!("should stream"),
    }
    assert_eq!(cache.len(), 0);
}

#[test]
fn decoded_buffer_is_never_mutated() {
    // Ruling B: here we only pin that decoded samples are an immutable shared
    // slice. The mixer no-mutation test lands with the mixer.
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a.wav");
    sine_wav(&p, 100);
    let d = decode_file(&p).unwrap();
    let _: &Arc<[f32]> = &d.samples;
    let second = Arc::clone(&d.samples);
    assert!(Arc::ptr_eq(&d.samples, &second));
    assert!(Arc::get_mut(&mut { second }).is_none());
}

#[test]
fn waveform_100_points_normalized_with_block_max_abs() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("ramp.wav");
    // Alternating sign: peaks use the absolute value.
    write_wav(&p, 1, 1000, 1000, |i, _| (i as f32 / 1000.0) * if i % 2 == 0 { 1.0 } else { -1.0 });
    let (peaks, dur) = waveform(&p, 100).unwrap();
    assert_eq!(peaks.len(), 100);
    assert!((dur - 1.0).abs() < 1e-9);
    // block = 10; peak i is max |x| in frames 10i..10i+10 = (10i+9)/1000, over top 0.999.
    for (i, v) in peaks.iter().enumerate() {
        let want = (10 * i + 9) as f32 / 999.0;
        assert!((v - want).abs() < 1e-5, "{i}: {v} vs {want}");
    }
    assert!((peaks[99] - 1.0).abs() < 1e-6);

    // Fewer frames than points: block 1, n = frames.
    let q = dir.path().join("short.wav");
    write_wav(&q, 1, 1000, 50, |i, _| (i + 1) as f32 / 50.0);
    assert_eq!(waveform(&q, 100).unwrap().0.len(), 50);

    // 250 frames: block 2, n = 100, the last 50 frames are dropped.
    let r = dir.path().join("mid.wav");
    write_wav(&r, 1, 1000, 250, |i, _| (i + 1) as f32 / 250.0);
    let (peaks, _) = waveform(&r, 100).unwrap();
    assert_eq!(peaks.len(), 100);
    assert!((peaks[99] - 1.0).abs() < 1e-6);

    // Stereo: max across channels.
    let s = dir.path().join("st.wav");
    write_wav(&s, 2, 1000, 200, |i, c| if c == 1 { (i % 2) as f32 * 0.5 } else { 0.1 });
    let (peaks, _) = waveform(&s, 10).unwrap();
    assert!(peaks.iter().all(|v| (v - 1.0).abs() < 1e-6));

    // Silence stays zero (no divide by zero).
    let z = dir.path().join("zero.wav");
    write_wav(&z, 1, 1000, 100, |_, _| 0.0);
    assert!(waveform(&z, 10).unwrap().0.iter().all(|v| *v == 0.0));

    // Lossy file with unknown frame count still produces points.
    assert_eq!(waveform(&fixture("tone_noxing.mp3"), 100).unwrap().0.len(), 100);
}

fn at_rate(cache: &mut AudioCache, p: &Path, rate: u32) -> Arc<Decoded> {
    match cache.get_at_rate(p, rate).unwrap() {
        Loaded::Cached(d) => d,
        Loaded::Stream(_) => panic!("unexpected stream"),
    }
}

#[test]
fn resampled_audio_is_cached_per_rate_and_shared() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a.wav");
    sine_wav(&p, 8000); // 1 s at 8 kHz, 32000 bytes
    let mut cache = AudioCache::new(1 << 20, 1 << 20);
    let a = at_rate(&mut cache, &p, 16000);
    assert_eq!((a.sample_rate, a.frames, a.channels), (16000, 16000, 1));
    assert_eq!(cache.resample_count(), 1);
    let b = at_rate(&mut cache, &p, 16000);
    assert!(Arc::ptr_eq(&a, &b), "second play at the same rate shares the buffer");
    assert_eq!(cache.resample_count(), 1);
    // Same rate as the file: the decoded buffer itself, no resample.
    let native = at_rate(&mut cache, &p, 8000);
    assert!(Arc::ptr_eq(&native, &loaded(&mut cache, &p)));
    assert_eq!(cache.resample_count(), 1);
    // Counted in the budget: decoded + resampled.
    assert_eq!(cache.total_bytes(), 32000 + 64000);
    // Another rate is another buffer; dropping rates frees it.
    let _ = at_rate(&mut cache, &p, 4000);
    assert_eq!(cache.total_bytes(), 32000 + 64000 + 16000);
    cache.retain_rates(&[16000]);
    assert_eq!(cache.total_bytes(), 32000 + 64000);
    assert!(Arc::ptr_eq(&a, &at_rate(&mut cache, &p, 16000)));
    assert_eq!(cache.resample_count(), 2);
}

#[test]
fn resampled_cache_invalidates_evicts_and_respects_budget() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a.wav");
    sine_wav(&p, 8000);
    let mut cache = AudioCache::new(1 << 20, 1 << 20);
    let a = at_rate(&mut cache, &p, 16000);
    // mtime change: decoded and resampled both rebuilt.
    let f = std::fs::File::options().write(true).open(&p).unwrap();
    f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
    drop(f);
    let b = at_rate(&mut cache, &p, 16000);
    assert!(!Arc::ptr_eq(&a, &b));
    assert_eq!(cache.resample_count(), 2);
    assert_eq!(cache.total_bytes(), 32000 + 64000);
    // evict (what unload calls) frees both.
    cache.evict(&p);
    assert_eq!((cache.len(), cache.total_bytes()), (0, 0));
    let _ = at_rate(&mut cache, &p, 16000);
    assert_eq!(cache.resample_count(), 3);
    // Budget: two files with their resampled copies (96000 bytes each) in a 150000 budget.
    let q = dir.path().join("b.wav");
    sine_wav(&q, 8000);
    let mut small = AudioCache::new(150_000, 1 << 20);
    let _ = at_rate(&mut small, &p, 16000);
    let _ = at_rate(&mut small, &q, 16000);
    assert_eq!(small.len(), 1, "older entry evicted with its resampled copy");
    assert_eq!(small.total_bytes(), 96000);
}
