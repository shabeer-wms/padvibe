//! Large files streamed from disk: a decoder thread fills an SPSC ring that the audio
//! callback drains without blocking.

use std::any::Any;
use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Weak};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use rtrb::{Consumer, Producer, RingBuffer};

use super::cache::StreamInfo;
use super::decode::decode_blocks;
use super::mixer::Source;
use super::source::{scaled_frames, Resample};

const POLL: Duration = Duration::from_millis(1);

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    paused: AtomicBool,
    /// Seek request: `target` is stored before `gen` is bumped.
    target: AtomicUsize,
    gen: AtomicU64,
    /// Last `gen` the decoder restarted for; it pushes nothing stale after storing it.
    ack: AtomicU64,
    /// Last `gen` whose stale ring contents the reader discarded; the decoder waits for it.
    drained: AtomicU64,
    /// `gen + 1` of the last run that ended (finished, failed or panicked); 0 before any.
    /// Stored after `end_frames`, so a reader that sees it also sees the final count.
    ended: AtomicU64,
    /// Device-rate frames, counted from the file start, that the ended run produced.
    end_frames: AtomicUsize,
}

impl Shared {
    fn should_abort(&self, gen: u64) -> bool {
        self.stop.load(Acquire) || self.gen.load(Acquire) != gen
    }

    /// Waits until unpaused and the reader has discarded everything older than `gen`.
    fn wait_ready(&self, gen: u64) {
        while (self.paused.load(Acquire) || self.drained.load(Acquire) != gen) && !self.should_abort(gen) {
            thread::sleep(POLL);
        }
    }
}

pub struct StreamSource {
    cons: Consumer<f32>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    channels: usize,
    total: usize,
    cursor: usize,
    /// Seek generation requested / last one whose stale ring contents were discarded.
    gen: u64,
    synced: u64,
}

impl StreamSource {
    /// Starts the decoder thread. `ring_frames` is the ring capacity in device-rate frames.
    pub fn open(info: StreamInfo, device_rate: u32, ring_frames: usize) -> io::Result<StreamSource> {
        Self::spawn(info, device_rate, ring_frames, false)
    }

    /// Like `open` but the decoder waits for `resume` (lets tests observe an underrun).
    #[doc(hidden)]
    pub fn open_paused(info: StreamInfo, device_rate: u32, ring_frames: usize) -> io::Result<StreamSource> {
        Self::spawn(info, device_rate, ring_frames, true)
    }

    #[doc(hidden)]
    pub fn resume(&self) {
        self.shared.paused.store(false, Release);
    }

    /// Dangling once the decoder thread has exited and released its state.
    #[doc(hidden)]
    pub fn decoder_liveness(&self) -> Weak<dyn Any + Send + Sync> {
        let w: Weak<dyn Any + Send + Sync> = Arc::downgrade(&self.shared) as _;
        w
    }

    fn spawn(info: StreamInfo, device_rate: u32, ring_frames: usize, paused: bool) -> io::Result<StreamSource> {
        let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidInput, m.to_string());
        let channels = info.channels as usize;
        if channels == 0 || info.sample_rate == 0 || device_rate == 0 {
            return Err(bad("stream needs a channel count and sample rate"));
        }
        std::fs::metadata(&info.path)?;
        let (prod, cons) = RingBuffer::new(ring_frames.max(1) * channels);
        let shared = Arc::new(Shared { paused: AtomicBool::new(paused), ..Default::default() });
        let total = scaled_frames(info.frames, info.sample_rate, device_rate);
        let thread = {
            let shared = shared.clone();
            thread::Builder::new().name("padvibe-stream".into()).spawn(move || decode_loop(info, device_rate, prod, &shared))?
        };
        Ok(StreamSource { cons, shared, thread: Some(thread), channels, total, cursor: 0, gen: 0, synced: 0 })
    }

    fn drain(&mut self) {
        let n = self.cons.slots();
        if let Ok(chunk) = self.cons.read_chunk(n) {
            chunk.commit_all();
        }
    }
}

impl Source for StreamSource {
    /// Never blocks; returns fewer frames (possibly 0) when the decoder has not caught up.
    fn read(&mut self, dst: &mut [f32], frames: usize) -> usize {
        if self.synced != self.gen {
            // After a seek: discard stale audio until the decoder confirms the restart.
            let acked = self.shared.ack.load(Acquire) == self.gen;
            self.drain();
            if !acked {
                return 0;
            }
            self.shared.drained.store(self.gen, Release);
            self.synced = self.gen;
        }
        let ch = self.channels;
        let n = frames.min(self.cons.slots() / ch).min(self.total_frames().saturating_sub(self.cursor));
        if n == 0 || self.cons.pop_entire_slice(&mut dst[..n * ch]).is_err() {
            return 0;
        }
        self.cursor += n;
        n
    }

    fn cursor_frames(&self) -> usize {
        self.cursor
    }

    fn seek(&mut self, frame: usize) {
        self.cursor = frame.min(self.total);
        self.shared.target.store(self.cursor, Relaxed);
        self.gen += 1;
        self.shared.gen.store(self.gen, Release);
    }

    /// The header's frame count, cut down to what the file really holds once the decoder has
    /// ended: the cursor then reaches it and the mixer ends the voice instead of waiting forever.
    fn total_frames(&self) -> usize {
        if self.shared.ended.load(Acquire) == self.gen + 1 {
            self.total.min(self.shared.end_frames.load(Relaxed))
        } else {
            self.total
        }
    }

    fn channels(&self) -> usize {
        self.channels
    }
}

impl Drop for StreamSource {
    fn drop(&mut self) {
        self.shared.stop.store(true, Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Pushes all of `data` into the ring, waiting for room. False when told to abort.
fn push_all(prod: &mut Producer<f32>, mut data: &[f32], shared: &Shared, gen: u64) -> bool {
    while !data.is_empty() {
        if shared.should_abort(gen) {
            return false;
        }
        let (_, rest) = prod.push_partial_slice(data);
        if rest.len() == data.len() {
            thread::sleep(POLL);
        }
        data = rest;
    }
    true
}

fn decode_loop(info: StreamInfo, device_rate: u32, mut prod: Producer<f32>, shared: &Shared) {
    let ch = info.channels as usize;
    while !shared.stop.load(Acquire) {
        let gen = shared.gen.load(Acquire);
        let start = shared.target.load(Relaxed);
        shared.ack.store(gen, Release);
        shared.wait_ready(gen);
        if !shared.should_abort(gen) {
            let mut produced = 0;
            // A panic must still end the stream, not leave the voice waiting on a dead thread.
            let _ = catch_unwind(AssertUnwindSafe(|| decode_from(&info, device_rate, ch, start, &mut prod, shared, gen, &mut produced)));
            if !shared.should_abort(gen) {
                shared.end_frames.store(produced, Relaxed);
                shared.ended.store(gen + 1, Release);
            }
        }
        // Ended (or aborted): idle until a seek or drop.
        while !shared.should_abort(gen) {
            thread::sleep(POLL);
        }
    }
}

// ponytail: a seek re-decodes from the file start and drops `start` frames; add container
// seeking if seeking deep into huge files feels slow.
#[allow(clippy::too_many_arguments)]
fn decode_from(
    info: &StreamInfo,
    device_rate: u32,
    ch: usize,
    start: usize,
    prod: &mut Producer<f32>,
    shared: &Shared,
    gen: u64,
    produced: &mut usize,
) {
    let mut rs = (info.sample_rate != device_rate).then(|| Resample::new(info.sample_rate, device_rate, ch));
    let mut skip = start * ch;
    let mut out: Vec<f32> = Vec::new();
    let mut feed = |data: &[f32], prod: &mut Producer<f32>| -> bool {
        *produced += data.len() / ch;
        let cut = skip.min(data.len());
        skip -= cut;
        push_all(prod, &data[cut..], shared, gen)
    };
    let done = decode_blocks(&info.path, |block| {
        shared.wait_ready(gen);
        // Also stops the skip phase, where nothing is pushed and `push_all` never looks.
        if shared.should_abort(gen) {
            return false;
        }
        match rs.as_mut() {
            Some(rs) => {
                out.clear();
                rs.push(block, &mut out);
                feed(&out, prod)
            }
            None => feed(block, prod),
        }
    });
    if let (Ok(_), Some(rs)) = (done, rs.as_mut()) {
        if !shared.should_abort(gen) {
            out.clear();
            rs.finish(&mut out);
            feed(&out, prod);
        }
    }
}
