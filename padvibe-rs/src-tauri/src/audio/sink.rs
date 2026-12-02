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

/// The input callback: one interleaved block of captured frames and the device's channel count.
pub type CaptureFn = Box<dyn FnMut(&[f32], usize) + Send>;

#[derive(Debug, Clone, PartialEq)]
pub enum SinkError {
    NotFound(String),
    Open(String),
    /// Another driver holds the hardware (only one ASIO driver can be open): never retried onto
    /// another device.
    Busy(String),
}

impl std::fmt::Display for SinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SinkError::NotFound(name) => write!(f, "device not found: {name}"),
            SinkError::Open(m) | SinkError::Busy(m) => write!(f, "{m}"),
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
    /// `sample_rate`: ask for that rate; the device's default when it does not support it.
    fn open(&self, name: &str, buffer_frames: u32, channels: Option<u16>, sample_rate: Option<u32>, render: RenderFn) -> Result<Box<dyn OutputSink>, SinkError>;
    /// Drops and recreates the host's view of the devices (recovery after repeated open failures).
    fn rebuild(&self) {}
    /// Input (capture) devices, raw.
    fn list_inputs(&self) -> Vec<DeviceInfo> {
        Vec::new()
    }
    /// Opens and starts a capture stream on all of the device's channels at its default rate,
    /// calling `capture` for every block. Dropping the stream closes it.
    fn open_input(&self, name: &str, _capture: CaptureFn) -> Result<Box<dyn InputStream>, SinkError> {
        Err(SinkError::NotFound(name.into()))
    }
}

pub trait InputStream: Send {
    fn sample_rate(&self) -> u32;
    fn channels(&self) -> u16;
    /// The device went away; the engine then closes the stream and shows "No signal".
    fn failed(&self) -> bool {
        false
    }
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

/// Open capture streams: (device, callback, channels, serial, lost flag).
type OpenInputs = Arc<Mutex<Vec<(String, CaptureFn, usize, u64, Arc<AtomicBool>)>>>;

/// Test double with no hardware: `pump` runs a device's render closure like its audio callback,
/// `pump_input` runs every capture callback open on an input device.
pub struct NullSinkFactory {
    /// (name, sample rate, channels); the first is the default.
    devices: Vec<(String, u32, u16)>,
    inputs: Vec<(String, u32, u16)>,
    open: OpenStreams,
    open_inputs: OpenInputs,
    fail_next: AtomicBool,
    serial: AtomicU64,
    /// Rates a device takes besides its default.
    rates: Vec<(String, u32)>,
    /// Devices that refuse to open as `SinkError::Busy`.
    busy: Vec<String>,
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
            inputs: Vec::new(),
            open: Default::default(),
            open_inputs: Default::default(),
            fail_next: AtomicBool::new(false),
            serial: AtomicU64::new(0),
            rates: Vec::new(),
            busy: Vec::new(),
        }
    }

    /// `device` also takes `rate`.
    pub fn with_rate(mut self, device: &str, rate: u32) -> Self {
        self.rates.push((device.to_string(), rate));
        self
    }

    /// `device` refuses to open, as a second ASIO driver does.
    pub fn with_busy(mut self, device: &str) -> Self {
        self.busy.push(device.to_string());
        self
    }

    /// Adds input devices: (name, sample rate, channels).
    pub fn with_inputs(mut self, inputs: &[(&str, u32, u16)]) -> Self {
        self.inputs = inputs.iter().map(|(n, r, c)| (n.to_string(), *r, *c)).collect();
        self
    }

    /// Runs every capture callback open on `device` with `frames` (interleaved, the device's
    /// channel count). Returns how many ran.
    pub fn pump_input(&self, device: &str, frames: &[f32]) -> usize {
        let mut open = lock(&self.open_inputs);
        let mut n = 0;
        for (name, capture, ch, _, _) in open.iter_mut() {
            if name == device {
                capture(frames, *ch);
                n += 1;
            }
        }
        n
    }

    /// Capture streams open on `device`.
    pub fn inputs_open(&self, device: &str) -> usize {
        lock(&self.open_inputs).iter().filter(|e| e.0 == device).count()
    }

    /// Marks every capture stream on `device` as lost (unplugged).
    pub fn lose_input(&self, device: &str) {
        for e in lock(&self.open_inputs).iter().filter(|e| e.0 == device) {
            e.4.store(true, Ordering::SeqCst);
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
    fn open(&self, name: &str, _buffer_frames: u32, channels: Option<u16>, sample_rate: Option<u32>, render: RenderFn) -> Result<Box<dyn OutputSink>, SinkError> {
        if self.busy.iter().any(|b| b == name) {
            return Err(SinkError::Busy(format!("{name}: another driver is in use")));
        }
        if self.fail_next.swap(false, Ordering::SeqCst) {
            return Err(SinkError::Open("simulated open failure".into()));
        }
        let (_, rate, ch) = self.devices.iter().find(|d| d.0 == name).ok_or_else(|| SinkError::NotFound(name.into()))?;
        let channels = channels.unwrap_or(*ch);
        let rate = sample_rate.filter(|r| self.rates.iter().any(|(n, x)| n == name && x == r)).unwrap_or(*rate);
        let serial = self.serial.fetch_add(1, Ordering::SeqCst);
        lock(&self.open).insert(name.to_string(), (Arc::new(Mutex::new(render)), channels as usize, serial));
        Ok(Box::new(NullSink { name: name.to_string(), rate, channels, serial, open: self.open.clone() }))
    }

    fn list_inputs(&self) -> Vec<DeviceInfo> {
        self.inputs
            .iter()
            .enumerate()
            .map(|(i, (name, _, ch))| DeviceInfo { id: i as i64, name: name.clone(), host_api: "Null".into(), channels: *ch, is_default: i == 0 })
            .collect()
    }

    fn open_input(&self, name: &str, capture: CaptureFn) -> Result<Box<dyn InputStream>, SinkError> {
        let (_, rate, ch) = self.inputs.iter().find(|d| d.0 == name).ok_or_else(|| SinkError::NotFound(name.into()))?;
        let serial = self.serial.fetch_add(1, Ordering::SeqCst);
        let lost = Arc::new(AtomicBool::new(false));
        lock(&self.open_inputs).push((name.to_string(), capture, *ch as usize, serial, lost.clone()));
        Ok(Box::new(NullInput { rate: *rate, channels: *ch, serial, lost, open: self.open_inputs.clone() }))
    }
}

struct NullInput {
    rate: u32,
    channels: u16,
    serial: u64,
    lost: Arc<AtomicBool>,
    open: OpenInputs,
}

impl InputStream for NullInput {
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn failed(&self) -> bool {
        self.lost.load(Ordering::SeqCst)
    }
}

impl Drop for NullInput {
    fn drop(&mut self) {
        let mut open = lock(&self.open);
        let gone = open.iter().position(|e| e.3 == self.serial).map(|i| open.swap_remove(i));
        drop(open);
        drop(gone); // the capture closure drops outside the lock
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
