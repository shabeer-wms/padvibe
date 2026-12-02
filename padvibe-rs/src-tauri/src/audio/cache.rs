use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use super::decode::{decode_blocks, probe_info, DecodeError, Decoded};
use super::source::Resample;

#[derive(Debug, Clone, PartialEq)]
pub struct StreamInfo {
    pub path: PathBuf,
    pub channels: u16,
    pub sample_rate: u32,
    pub frames: usize,
}

#[derive(Debug)]
pub enum Loaded {
    Cached(Arc<Decoded>),
    Stream(StreamInfo),
}

struct Entry {
    decoded: Arc<Decoded>,
    /// The same audio resampled to device rates, built on demand and shared by every voice.
    resampled: Vec<Arc<Decoded>>,
    mtime: SystemTime,
    size: u64,
    last_used: u64,
}

/// Decoded audio kept in memory, least-recently-used first out once the total
/// passes the budget (the newest entry is always kept). Files whose decoded
/// size exceeds the stream threshold are never cached.
pub struct AudioCache {
    budget_bytes: usize,
    stream_threshold_bytes: usize,
    entries: HashMap<PathBuf, Entry>,
    total: usize,
    clock: u64,
    resamples: usize,
}

fn bytes_of(d: &Decoded) -> usize {
    d.samples.len() * 4
}

fn entry_bytes(e: &Entry) -> usize {
    bytes_of(&e.decoded) + e.resampled.iter().map(|r| bytes_of(r)).sum::<usize>()
}

/// Whole-clip resample (slow for long clips: engine thread only, once per path and rate).
fn resample(d: &Decoded, rate: u32) -> Decoded {
    let ch = (d.channels as usize).max(1);
    let mut rs = Resample::new(d.sample_rate, rate, ch);
    let mut out = Vec::with_capacity(d.samples.len() * rate as usize / d.sample_rate as usize + 1024 * ch);
    rs.push(&d.samples[..d.frames * ch], &mut out);
    rs.finish(&mut out);
    Decoded { frames: out.len() / ch, samples: out.into(), channels: d.channels, sample_rate: rate }
}

impl AudioCache {
    pub fn new(budget_bytes: usize, stream_threshold_bytes: usize) -> Self {
        Self { budget_bytes, stream_threshold_bytes, entries: HashMap::new(), total: 0, clock: 0, resamples: 0 }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.total
    }

    pub fn get_or_load(&mut self, path: &Path) -> Result<Loaded, DecodeError> {
        let meta = std::fs::metadata(path)?;
        let (mtime, size) = (meta.modified()?, meta.len());
        self.clock += 1;
        if let Some(e) = self.entries.get_mut(path) {
            if e.mtime == mtime && e.size == size {
                e.last_used = self.clock;
                return Ok(Loaded::Cached(Arc::clone(&e.decoded)));
            }
            self.evict(path); // changed on disk
        }

        let (channels, sample_rate, frames) = probe_info(path)?;
        let stream = |frames| Loaded::Stream(StreamInfo { path: path.to_path_buf(), channels, sample_rate, frames });
        let over = |bytes: usize| bytes > self.stream_threshold_bytes;
        if let Some(f) = frames {
            if over(f.saturating_mul(channels as usize).saturating_mul(4)) {
                return Ok(stream(f));
            }
        }

        // Frame count unknown (or untrustworthy): decode, and once the running
        // size passes the threshold stop storing but keep counting so the
        // stream gets its real length.
        // ponytail: decodes the whole file just to count frames; add a cheap length scan if long header-less mp3s matter.
        let mut samples: Vec<f32> = Vec::new();
        let mut counted = 0usize;
        let mut streaming = false;
        let (channels, sample_rate) = decode_blocks(path, |b| {
            counted += b.len();
            if !streaming {
                if over(counted * 4) {
                    streaming = true;
                    samples = Vec::new();
                } else {
                    samples.extend_from_slice(b);
                }
            }
            true
        })?;
        if streaming {
            return Ok(Loaded::Stream(StreamInfo {
                path: path.to_path_buf(),
                channels,
                sample_rate,
                frames: counted / channels as usize,
            }));
        }

        let frames = samples.len() / channels as usize;
        let decoded = Arc::new(Decoded { samples: samples.into(), channels, sample_rate, frames });
        self.total += bytes_of(&decoded);
        self.entries.insert(
            path.to_path_buf(),
            Entry { decoded: Arc::clone(&decoded), resampled: Vec::new(), mtime, size, last_used: self.clock },
        );
        self.trim();
        Ok(Loaded::Cached(decoded))
    }

    /// The cached decode of `path` (at the file's rate) if it is still current; never decodes.
    pub fn peek(&self, path: &Path) -> Option<Arc<Decoded>> {
        let meta = std::fs::metadata(path).ok()?;
        let e = self.entries.get(path)?;
        (e.mtime == meta.modified().ok()? && e.size == meta.len()).then(|| Arc::clone(&e.decoded))
    }

    /// Least recently used out until within budget; the newest entry always stays.
    fn trim(&mut self) {
        while self.total > self.budget_bytes && self.entries.len() > 1 {
            let victim = self.entries.iter().min_by_key(|(_, e)| e.last_used).map(|(p, _)| p.clone()).unwrap();
            self.evict(&victim);
        }
    }

    /// `get_or_load`, with cached audio at `rate`: resampled once, then shared and counted in
    /// the budget until the file changes, the entry is evicted, or `retain_rates` drops the rate.
    pub fn get_at_rate(&mut self, path: &Path, rate: u32) -> Result<Loaded, DecodeError> {
        let d = match self.get_or_load(path)? {
            Loaded::Cached(d) if d.sample_rate != rate && rate > 0 => d,
            other => return Ok(other),
        };
        if let Some(r) = self.entries.get(path).and_then(|e| e.resampled.iter().find(|r| r.sample_rate == rate)) {
            return Ok(Loaded::Cached(Arc::clone(r)));
        }
        let r = Arc::new(resample(&d, rate));
        self.resamples += 1;
        if let Some(e) = self.entries.get_mut(path) {
            e.resampled.push(Arc::clone(&r));
            self.total += bytes_of(&r);
            self.trim();
        }
        Ok(Loaded::Cached(r))
    }

    /// Drops resampled copies for rates no open device uses.
    pub fn retain_rates(&mut self, rates: &[u32]) {
        for e in self.entries.values_mut() {
            e.resampled.retain(|r| {
                let keep = rates.contains(&r.sample_rate);
                if !keep {
                    self.total -= bytes_of(r);
                }
                keep
            });
        }
    }

    /// Whole-clip resamples done so far.
    pub fn resample_count(&self) -> usize {
        self.resamples
    }

    pub fn evict(&mut self, path: &Path) {
        if let Some(e) = self.entries.remove(path) {
            self.total -= entry_bytes(&e);
        }
    }
}
