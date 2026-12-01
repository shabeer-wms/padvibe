//! Output devices as the engine sees them. cpal sits behind these traits; tests use the null sink.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone, Debug, PartialEq)]
pub struct DeviceInfo {
    pub id: i64,
    pub name: String,
    pub host_api: String,
    pub channels: u16,
    pub is_default: bool,
}

/// The audio callback: fills one interleaved block at the device's rate and channel count.
pub type RenderFn = Box<dyn FnMut(&mut [f32]) + Send>;

#[derive(Debug, Clone, PartialEq)]
pub enum SinkError {
    NotFound(String),
    Open(String),
}

impl std::fmt::Display for SinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SinkError::NotFound(name) => write!(f, "device not found: {name}"),
            SinkError::Open(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for SinkError {}

/// Every call may block (native audio APIs do): the engine makes them on helper threads.
pub trait SinkFactory: Send + Sync {
    /// Output devices, raw (the engine dedupes and numbers them with `devices::number_devices`).
    fn list(&self) -> Vec<DeviceInfo>;
    fn default_name(&self) -> Option<String>;
    /// Opens and starts a stream that calls `render` for every block. Dropping the sink closes it.
    /// `channels`: ask for that many output channels instead of the device's default.
    fn open(&self, name: &str, buffer_frames: u32, channels: Option<u16>, render: RenderFn) -> Result<Box<dyn OutputSink>, SinkError>;
    /// Drops and recreates the host's view of the devices (recovery after repeated open failures).
    fn rebuild(&self) {}
}

pub trait OutputSink: Send {
    fn sample_rate(&self) -> u32;
    fn channels(&self) -> u16;
    fn name(&self) -> String;
    /// The device went away (unplugged, invalidated); the engine then closes the stream.
    fn failed(&self) -> bool {
        false
    }
}

/// Name -> (callback, channels, serial of the sink that owns the entry).
type OpenStreams = Arc<Mutex<HashMap<String, (Arc<Mutex<RenderFn>>, usize, u64)>>>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Test double with no hardware: `pump` runs a device's render closure like its audio callback.
pub struct NullSinkFactory {
    /// (name, sample rate, channels); the first is the default.
    devices: Vec<(String, u32, u16)>,
    open: OpenStreams,
    fail_next: AtomicBool,
    serial: AtomicU64,
}

impl Default for NullSinkFactory {
    /// One 48 kHz stereo device named "Null Output".
    fn default() -> Self {
        Self::new(&[("Null Output", 48000, 2)])
    }
}

impl NullSinkFactory {
    pub fn new(devices: &[(&str, u32, u16)]) -> Self {
        NullSinkFactory {
            devices: devices.iter().map(|(n, r, c)| (n.to_string(), *r, *c)).collect(),
            open: Default::default(),
            fail_next: AtomicBool::new(false),
            serial: AtomicU64::new(0),
        }
    }

    /// The next `open` fails (a device refusing the stream).
    pub fn fail_next_open(&self) {
        self.fail_next.store(true, Ordering::SeqCst);
    }

    /// Runs the device's callback for `frames` frames and returns the block; empty when not open.
    pub fn pump(&self, device: &str, frames: usize) -> Vec<f32> {
        let Some((render, channels, _)) = lock(&self.open).get(device).cloned() else {
            return Vec::new();
        };
        let mut buf = vec![0.0; frames * channels];
        (lock(&render))(&mut buf);
        buf
    }
}

impl SinkFactory for NullSinkFactory {
    fn list(&self) -> Vec<DeviceInfo> {
        self.devices
            .iter()
            .enumerate()
            .map(|(i, (name, _, ch))| DeviceInfo {
                id: i as i64,
                name: name.clone(),
                host_api: "Null".into(),
                channels: *ch,
                is_default: i == 0,
            })
            .collect()
    }

    fn default_name(&self) -> Option<String> {
        self.devices.first().map(|d| d.0.clone())
    }

    /// The latest stream opened on a name is the one `pump` runs.
    fn open(&self, name: &str, _buffer_frames: u32, channels: Option<u16>, render: RenderFn) -> Result<Box<dyn OutputSink>, SinkError> {
        if self.fail_next.swap(false, Ordering::SeqCst) {
            return Err(SinkError::Open("simulated open failure".into()));
        }
        let (_, rate, ch) = self.devices.iter().find(|d| d.0 == name).ok_or_else(|| SinkError::NotFound(name.into()))?;
        let channels = channels.unwrap_or(*ch);
        let serial = self.serial.fetch_add(1, Ordering::SeqCst);
        lock(&self.open).insert(name.to_string(), (Arc::new(Mutex::new(render)), channels as usize, serial));
        Ok(Box::new(NullSink { name: name.to_string(), rate: *rate, channels, serial, open: self.open.clone() }))
    }
}

struct NullSink {
    name: String,
    rate: u32,
    channels: u16,
    serial: u64,
    open: OpenStreams,
}

impl OutputSink for NullSink {
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn name(&self) -> String {
        self.name.clone()
    }
}

impl Drop for NullSink {
    fn drop(&mut self) {
        let mut open = lock(&self.open);
        // A newer stream on the same name keeps its entry.
        let closed = if open.get(&self.name).is_some_and(|e| e.2 == self.serial) { open.remove(&self.name) } else { None };
        drop(open);
        drop(closed); // the render closure (and any voices in it) drops here, outside the map lock
    }
}
