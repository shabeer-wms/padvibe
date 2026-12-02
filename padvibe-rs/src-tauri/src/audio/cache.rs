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

#[derive(Debug, Clone)]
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

/// A load done off the engine thread, ready for `AudioCache::insert`.
pub struct Prepared {
    path: PathBuf,
    mtime: SystemTime,
    size: u64,
    kind: Prep,
}

enum Prep {
    Stream(StreamInfo),
    Clip { base: Arc<Decoded>, at_rate: Option<Arc<Decoded>> },
}

/// The slow part of a load, safe on any thread: decodes `path` (unless `base`, its current cached
/// decode, is given) and resamples it to `rate` (0: the file's rate). Files whose decoded size
/// passes `stream_threshold_bytes` come back as a stream.
pub fn prepare(path: &Path, rate: u32, base: Option<Arc<Decoded>>, stream_threshold_bytes: usize) -> Result<Prepared, DecodeError> {
    let meta = std::fs::metadata(path)?;
    let (mtime, size) = (meta.modified()?, meta.len());
    let done = |kind| Ok(Prepared { path: path.to_path_buf(), mtime, size, kind });
    let base = match base {
        Some(b) => b,
        None => match load(path, stream_threshold_bytes)? {
            Loaded::Stream(info) => return done(Prep::Stream(info)),
            Loaded::Cached(d) => d,
        },
    };
    let at_rate = (rate > 0 && base.sample_rate != rate).then(|| Arc::new(resample(&base, rate)));
    done(Prep::Clip { base, at_rate })
}

/// Probes, then decodes the whole file (or says to stream it).
fn load(path: &Path, stream_threshold_bytes: usize) -> Result<Loaded, DecodeError> {
    let (channels, sample_rate, frames) = probe_info(path)?;
    let stream = |frames| Loaded::Stream(StreamInfo { path: path.to_path_buf(), channels, sample_rate, frames });
    let over = |bytes: usize| bytes > stream_threshold_bytes;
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
        return Ok(Loaded::Stream(StreamInfo { path: path.to_path_buf(), channels, sample_rate, frames: counted / channels as usize }));
    }
    let frames = samples.len() / channels as usize;
    Ok(Loaded::Cached(Arc::new(Decoded { samples: samples.into(), channels, sample_rate, frames })))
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

/// Whole-clip resample (slow for long clips: never on the engine thread; once per path and rate).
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

    /// `lookup`, else `prepare` + `insert` right here (blocks: tests and tools, not the engine thread).
    pub fn get_or_load(&mut self, path: &Path) -> Result<Loaded, DecodeError> {
        self.get_at_rate(path, 0)
    }

    /// Cached audio of `path` at `rate` (0: the file's rate) if it is still current. Never
    /// decodes or resamples, so the engine thread can call it; a miss goes to `prepare`.
    pub fn lookup(&mut self, path: &Path, rate: u32) -> Option<Loaded> {
        let meta = std::fs::metadata(path).ok()?;
        let (mtime, size) = (meta.modified().ok()?, meta.len());
        self.clock += 1;
        let e = self.entries.get_mut(path)?;
        if e.mtime != mtime || e.size != size {
            self.evict(path); // changed on disk
            return None;
        }
        e.last_used = self.clock;
        if rate == 0 || e.decoded.sample_rate == rate {
            return Some(Loaded::Cached(Arc::clone(&e.decoded)));
        }
        e.resampled.iter().find(|r| r.sample_rate == rate).map(|r| Loaded::Cached(Arc::clone(r)))
    }

    /// Stores what `prepare` built and returns it at the rate it was prepared for. `evict` false
    /// (a preload) keeps it only if it fits without pushing anything else out.
    pub fn insert(&mut self, p: Prepared, evict: bool) -> Loaded {
        let (base, at_rate) = match p.kind {
            Prep::Stream(info) => return Loaded::Stream(info),
            Prep::Clip { base, at_rate } => (base, at_rate),
        };
        let out = Loaded::Cached(Arc::clone(at_rate.as_ref().unwrap_or(&base)));
        let current = self.entries.get(&p.path).is_some_and(|e| e.mtime == p.mtime && e.size == p.size);
        let added = if current { 0 } else { bytes_of(&base) } + at_rate.as_ref().map_or(0, |r| bytes_of(r));
        if !evict && self.total + added > self.budget_bytes {
            return out;
        }
        if !current {
            self.evict(&p.path);
            self.total += bytes_of(&base);
            self.entries.insert(p.path.clone(), Entry { decoded: base, resampled: Vec::new(), mtime: p.mtime, size: p.size, last_used: 0 });
        }
        self.clock += 1;
        let e = self.entries.get_mut(&p.path).expect("just stored");
        e.last_used = self.clock;
        if let Some(r) = at_rate.filter(|r| !e.resampled.iter().any(|x| x.sample_rate == r.sample_rate)) {
            self.total += bytes_of(&r);
            self.resamples += 1;
            e.resampled.push(r);
        }
        self.trim();
        out
    }

    /// `lookup` would hit (without marking it used).
    pub fn cached(&self, path: &Path, rate: u32) -> bool {
        self.peek(path).is_some_and(|d| {
            rate == 0 || d.sample_rate == rate || self.entries[path].resampled.iter().any(|r| r.sample_rate == rate)
        })
    }

    /// Below the budget: a preload may still add something.
    pub fn has_room(&self) -> bool {
        self.total < self.budget_bytes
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
        if let Some(l) = self.lookup(path, rate) {
            return Ok(l);
        }
        let p = prepare(path, rate, self.peek(path), self.stream_threshold_bytes)?;
        Ok(self.insert(p, true))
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
