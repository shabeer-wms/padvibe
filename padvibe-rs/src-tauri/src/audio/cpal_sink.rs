//! Real output devices through cpal. Every host API of the build is usable at the same time
//! (Windows: WASAPI, plus ASIO with the `asio` feature). Devices of the selected host (the
//! platform default unless chosen) keep their plain names; the others are "<host>: <name>".
//!
//! A cpal stream is not `Send` on every platform and closing one can block, so each stream lives
//! on its own thread: `open` waits for that thread to build and start it, and dropping the sink
//! tells the thread to close the stream and WAITS until it has. The engine drops sinks on helper
//! threads with a deadline, so a close that hangs is measured there (`Wedged`, device blocked)
//! and a reopen of the same device never overlaps the native close.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, ErrorKind, SampleFormat, StreamConfig, SupportedBufferSize, SupportedStreamConfig};
use crossbeam_channel::{bounded, unbounded, Receiver, Sender};

use super::sink::{CaptureFn, DeviceInfo, InputStream, OutputSink, RenderFn, SinkError, SinkFactory};

/// Frames rendered per pass for integer devices (the callback converts from this f32 scratch).
const SCRATCH_FRAMES: usize = 4096;

/// Every call builds a fresh host, so `rebuild` has nothing to drop.
#[derive(Default)]
pub struct CpalSinkFactory;

/// The host whose devices have plain names; None is the platform default.
static SELECTED_HOST: Mutex<Option<cpal::HostId>> = Mutex::new(None);

/// Listing ASIO loads every installed driver, which a bad driver can crash, so someone using only
/// WASAPI must never pay for it: ASIO is listed once it is the driver, an ASIO device is opened,
/// or the user presses Query devices.
static ASIO_WANTED: AtomicBool = AtomicBool::new(false);

pub fn want_asio() {
    ASIO_WANTED.store(true, Relaxed);
}

/// Whether a listing should include host `id`.
fn lists(id_is_asio: bool, id_is_selected: bool, wanted: bool) -> bool {
    !id_is_asio || id_is_selected || wanted
}

/// The host named `name` among `available` ("default", unknown or unavailable: None).
fn resolve_host(name: &str, available: &[cpal::HostId]) -> Option<cpal::HostId> {
    available.iter().copied().find(|h| h.name().eq_ignore_ascii_case(name))
}

/// Selects the host for later calls: "default", or the name of one of `available_host_names`.
/// An unknown name selects the default. Returns whether a named host was selected.
pub fn select_host(name: &str) -> bool {
    let id = resolve_host(name, &cpal::available_hosts());
    *SELECTED_HOST.lock().unwrap_or_else(|e| e.into_inner()) = id;
    id.is_some()
}

/// Names of the hosts this build can use (ASIO appears only in builds with the `asio` feature).
pub fn available_host_names() -> Vec<String> {
    cpal::available_hosts().iter().map(|h| h.name().to_string()).collect()
}

fn selected_host() -> cpal::HostId {
    SELECTED_HOST.lock().unwrap_or_else(|e| e.into_inner()).unwrap_or_else(|| cpal::default_host().id())
}

fn host(id: cpal::HostId) -> cpal::Host {
    cpal::host_from_id(id).unwrap_or_else(|_| cpal::default_host())
}

/// "<host>: <device>" with a known host gives (its index, the device); anything else is a plain
/// name on the selected host.
fn split_host<'a>(name: &'a str, hosts: &[&str]) -> (Option<usize>, &'a str) {
    hosts
        .iter()
        .enumerate()
        .find_map(|(i, h)| Some((Some(i), name.strip_prefix(h)?.strip_prefix(": ")?)))
        .unwrap_or((None, name))
}

/// The host and the plain device name a (possibly qualified) name means.
fn locate(name: &str) -> (cpal::HostId, String) {
    let ids = cpal::available_hosts();
    let names: Vec<&str> = ids.iter().map(|h| h.name()).collect();
    let (i, bare) = split_host(name, &names);
    let id = i.map_or_else(selected_host, |i| ids[i]);
    if is_asio(id) {
        want_asio();
    }
    (id, bare.to_string())
}

fn device_name(d: &cpal::Device) -> String {
    d.description().map(|x| x.name().to_string()).unwrap_or_else(|_| d.to_string())
}

fn is_asio(id: cpal::HostId) -> bool {
    id.name().eq_ignore_ascii_case("asio")
}

/// Only one ASIO driver can be loaded: why `want` cannot open while `open` drivers stream.
fn asio_conflict<'a>(mut open: impl Iterator<Item = &'a str>, want: &str) -> Option<String> {
    open.find(|o| *o != want)
        .map(|o| format!("Cannot open ASIO driver \"{want}\": \"{o}\" is in use, and only one ASIO driver can be open at a time"))
}

/// ASIO needs its own rules: cpal's enumeration LOADS each driver, only one driver can be loaded
/// at a time, and drivers are COM objects tied to the thread that made them. So every ASIO call
/// runs on one long-lived thread, which enumerates once and owns every ASIO stream.
#[derive(Default)]
struct Asio {
    devices: Vec<cpal::Device>,
    /// Open streams with their driver's name.
    streams: HashMap<u64, (String, cpal::Stream)>,
    next: u64,
}

impl Asio {
    /// Enumerated once (while nothing is loaded) and kept; an empty result is retried.
    fn devices(&mut self) -> Vec<cpal::Device> {
        if self.devices.is_empty() {
            tracing::info!("enumerating ASIO drivers");
            let asio = cpal::available_hosts().into_iter().find(|h| is_asio(*h));
            self.devices = asio.and_then(|id| host(id).devices().ok()).map(|d| d.collect()).unwrap_or_default();
            let names: Vec<String> = self.devices.iter().map(device_name).collect();
            tracing::info!(?names, "ASIO drivers found");
        }
        self.devices.clone()
    }
}

type AsioJob = Box<dyn FnOnce(&mut Asio) + Send>;

/// Runs `f` on the ASIO thread and waits for it. None when that thread has died.
fn on_asio<R: Send + 'static>(f: impl FnOnce(&mut Asio) -> R + Send + 'static) -> Option<R> {
    static THREAD: OnceLock<Sender<AsioJob>> = OnceLock::new();
    let jobs = THREAD.get_or_init(|| {
        let (tx, rx) = unbounded::<AsioJob>();
        // A spawn failure drops `rx`, so every send below fails and callers see None.
        let _ = thread::Builder::new().name("padvibe-asio".into()).spawn(move || {
            let mut state = Asio::default();
            for job in rx {
                job(&mut state);
            }
        });
        tx
    });
    let (tx, rx) = bounded(1);
    jobs.send(Box::new(move |state| {
        let _ = tx.send(f(state));
    }))
    .ok()?;
    rx.recv().ok()
}

/// Asking any other host never touches ASIO drivers.
fn all_devices(id: cpal::HostId) -> Vec<cpal::Device> {
    if is_asio(id) {
        return on_asio(Asio::devices).unwrap_or_default();
    }
    host(id).devices().map(|d| d.collect()).unwrap_or_default()
}

fn max_output_channels(d: &cpal::Device) -> Option<u16> {
    d.supported_output_configs().ok()?.map(|c| c.channels()).max()
}

fn max_input_channels(d: &cpal::Device) -> Option<u16> {
    d.supported_input_configs().ok()?.map(|c| c.channels()).max()
}

/// ASIO has no default: the first driver with outputs stands in (without enumerating again).
fn default_output_name(id: cpal::HostId) -> Option<String> {
    if is_asio(id) {
        return all_devices(id).iter().find(|d| max_output_channels(d).is_some()).map(device_name);
    }
    host(id).default_output_device().map(|d| device_name(&d))
}

/// Every host's devices for one direction, the unselected hosts' names qualified.
fn list_all(input: bool) -> Vec<DeviceInfo> {
    let selected = selected_host();
    let mut out = Vec::new();
    for id in cpal::available_hosts() {
        if !lists(is_asio(id), id == selected, ASIO_WANTED.load(Relaxed)) {
            continue;
        }
        // ASIO has no default input.
        let default = match (id == selected, input) {
            (false, _) => None,
            (true, false) => default_output_name(id),
            (true, true) if is_asio(id) => None,
            (true, true) => host(id).default_input_device().map(|d| device_name(&d)),
        };
        for d in all_devices(id) {
            let Some(channels) = (if input { max_input_channels(&d) } else { max_output_channels(&d) }) else { continue };
            let name = device_name(&d);
            let is_default = default.as_ref() == Some(&name);
            let name = if id == selected { name } else { format!("{}: {name}", id.name()) };
            out.push(DeviceInfo { id: 0, name, host_api: id.name().into(), channels, is_default });
        }
    }
    out
}

/// Some ASIO drivers (Realtek) report a 0 Hz default until a stream runs: use 48 kHz if offered.
fn known_rate(default: Result<SupportedStreamConfig, cpal::Error>, ranges: Option<Vec<cpal::SupportedStreamConfigRange>>) -> Result<SupportedStreamConfig, SinkError> {
    if let Ok(c) = &default {
        if c.sample_rate() > 0 {
            return Ok(*c);
        }
    }
    let ranges = ranges.unwrap_or_default();
    ranges
        .iter()
        .find(|c| c.contains_rate(48_000))
        .map(|c| c.with_sample_rate(48_000))
        .or_else(|| ranges.iter().find(|c| c.max_sample_rate() > 0).map(|c| c.with_max_sample_rate()))
        .ok_or_else(|| match default {
            Err(e) => SinkError::Open(e.to_string()),
            Ok(_) => SinkError::Open("the driver reports no usable sample rate".into()),
        })
}

type Started = Result<(cpal::Stream, u32, u16), SinkError>;

/// Builds the stream for `name` and holds it until `close_rx` ends, on this thread (or, for ASIO,
/// on the ASIO thread). Reports the outcome on `ready`.
fn hold_stream(name: String, input: bool, close_rx: Receiver<()>, ready: Sender<Result<(u32, u16), SinkError>>, start: impl FnOnce(cpal::Device) -> Started + Send + 'static) {
    let (id, bare) = locate(&name);
    let driver = bare.clone();
    let find = move |devices: Vec<cpal::Device>| {
        devices
            .into_iter()
            .find(|d| device_name(d) == bare && if input { max_input_channels(d).is_some() } else { max_output_channels(d).is_some() })
            .ok_or_else(|| SinkError::NotFound(name.clone()))
    };
    if !is_asio(id) {
        match find(all_devices(id)).and_then(start) {
            Ok((stream, rate, ch)) => {
                let _ = ready.send(Ok((rate, ch)));
                let _ = close_rx.recv(); // until the sink is dropped
                drop(stream);
            }
            Err(e) => {
                let _ = ready.send(Err(e));
            }
        }
        return;
    }
    let opened = on_asio(move |asio| {
        if let Some(why) = asio_conflict(asio.streams.values().map(|(d, _)| d.as_str()), &driver) {
            return Err(SinkError::Busy(why));
        }
        let (stream, rate, ch) = find(asio.devices()).and_then(start)?;
        asio.next += 1;
        asio.streams.insert(asio.next, (driver, stream));
        Ok::<_, SinkError>((asio.next, rate, ch))
    });
    match opened.unwrap_or_else(|| Err(SinkError::Open("the ASIO thread ended".into()))) {
        Ok((key, rate, ch)) => {
            let _ = ready.send(Ok((rate, ch)));
            let _ = close_rx.recv();
            on_asio(move |asio| drop(asio.streams.remove(&key)));
        }
        Err(e) => {
            let _ = ready.send(Err(e));
        }
    }
}

impl SinkFactory for CpalSinkFactory {
    fn list(&self) -> Vec<DeviceInfo> {
        list_all(false)
    }

    fn default_name(&self) -> Option<String> {
        default_output_name(selected_host())
    }

    fn open(&self, name: &str, buffer_frames: u32, channels: Option<u16>, sample_rate: Option<u32>, render: RenderFn) -> Result<Box<dyn OutputSink>, SinkError> {
        let (ready_tx, ready_rx) = bounded(1);
        let (close_tx, close_rx) = bounded::<()>(0);
        let (done_tx, done_rx) = bounded::<()>(0);
        let failed = Arc::new(AtomicBool::new(false));
        let (n, lost) = (name.to_string(), failed.clone());
        thread::Builder::new()
            .name(format!("padvibe-stream-{name}"))
            .spawn(move || {
                let _done = done_tx; // dropped after the stream, even on a panic: releases `CpalSink::drop`
                let device_name = n.clone();
                hold_stream(n, false, close_rx, ready_tx, move |device| start_stream(&device_name, device, buffer_frames, channels, sample_rate, render, lost));
            })
            .map_err(|e| SinkError::Open(format!("cannot start a stream thread: {e}")))?;
        let (rate, ch) = ready_rx.recv().map_err(|_| SinkError::Open("stream thread ended".into()))??;
        Ok(Box::new(CpalSink { name: name.into(), rate, channels: ch, failed, close: Some(close_tx), done: done_rx }))
    }

    fn list_inputs(&self) -> Vec<DeviceInfo> {
        list_all(true)
    }

    /// Same thread model as `open`: the stream lives on its own thread; dropping it waits for the close.
    fn open_input(&self, name: &str, capture: CaptureFn) -> Result<Box<dyn InputStream>, SinkError> {
        let (ready_tx, ready_rx) = bounded(1);
        let (close_tx, close_rx) = bounded::<()>(0);
        let (done_tx, done_rx) = bounded::<()>(0);
        let failed = Arc::new(AtomicBool::new(false));
        let (n, lost) = (name.to_string(), failed.clone());
        thread::Builder::new()
            .name(format!("padvibe-input-{name}"))
            .spawn(move || {
                let _done = done_tx;
                let device_name = n.clone();
                hold_stream(n, true, close_rx, ready_tx, move |device| start_input(&device_name, device, capture, lost));
            })
            .map_err(|e| SinkError::Open(format!("cannot start a stream thread: {e}")))?;
        let (rate, ch) = ready_rx.recv().map_err(|_| SinkError::Open("stream thread ended".into()))??;
        Ok(Box::new(CpalSink { name: name.into(), rate, channels: ch, failed, close: Some(close_tx), done: done_rx }))
    }
}

/// The device's widest config at its default rate (a Dante receiver exposes all its channels),
/// else its default.
fn start_input(name: &str, device: cpal::Device, mut capture: CaptureFn, lost: Arc<AtomicBool>) -> Started {
    // Breadcrumbs: a native driver crash leaves no panic, so the last line says where it died.
    tracing::info!(device = name, "opening input stream");
    let default = known_rate(device.default_input_config(), device.supported_input_configs().ok().map(|c| c.collect()))?;
    let rate = default.sample_rate();
    let widest = device
        .supported_input_configs()
        .ok()
        .and_then(|all| all.filter(|c| c.sample_format() == default.sample_format() && c.contains_rate(rate)).max_by_key(|c| c.channels()));
    let supported = widest.map(|c| c.with_sample_rate(rate)).unwrap_or(default);
    let config = StreamConfig { channels: supported.channels(), sample_rate: supported.sample_rate(), buffer_size: BufferSize::Default };
    let on_error = move |e: cpal::Error| {
        if matches!(e.kind(), ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated) {
            lost.store(true, Relaxed);
        }
    };
    let ch = config.channels as usize;
    let mut scratch = vec![0.0f32; SCRATCH_FRAMES * ch]; // owned by the callback; never resized
    let built = match supported.sample_format() {
        SampleFormat::F32 => device.build_input_stream(config, move |data: &[f32], _: &_| capture(data, ch), on_error, None),
        SampleFormat::I16 => device.build_input_stream(
            config,
            move |data: &[i16], _: &_| capture_converted(&mut capture, &mut scratch, data, ch, |s| s as f32 / 32768.0),
            on_error,
            None,
        ),
        SampleFormat::I32 => device.build_input_stream(
            config,
            move |data: &[i32], _: &_| capture_converted(&mut capture, &mut scratch, data, ch, |s| s as f32 / 2_147_483_648.0),
            on_error,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            config,
            move |data: &[u16], _: &_| capture_converted(&mut capture, &mut scratch, data, ch, |s| (s as f32 - 32768.0) / 32768.0),
            on_error,
            None,
        ),
        SampleFormat::I24 => device.build_input_stream(
            config,
            move |data: &[cpal::I24], _: &_| capture_converted(&mut capture, &mut scratch, data, ch, |s| s.inner() as f32 / 8_388_608.0),
            on_error,
            None,
        ),
        SampleFormat::F64 => device.build_input_stream(config, move |data: &[f64], _: &_| capture_converted(&mut capture, &mut scratch, data, ch, |s| s as f32), on_error, None),
        other => return Err(SinkError::Open(format!("unsupported sample format {other}"))),
    };
    let stream = built.map_err(|e| SinkError::Open(e.to_string()))?;
    tracing::info!(device = name, format = %supported.sample_format(), channels = config.channels, rate = config.sample_rate, "stream built, starting");
    stream.play().map_err(|e| SinkError::Open(e.to_string()))?;
    Ok((stream, config.sample_rate, config.channels))
}

/// Converts into the f32 scratch in whole-frame passes and hands each pass on. No allocation.
fn capture_converted<T: Copy>(capture: &mut CaptureFn, scratch: &mut [f32], data: &[T], ch: usize, convert: impl Fn(T) -> f32) {
    let pass = scratch.len() / ch.max(1) * ch.max(1);
    for chunk in data.chunks(pass.max(1)) {
        let block = &mut scratch[..chunk.len()];
        for (o, s) in block.iter_mut().zip(chunk) {
            *o = convert(*s);
        }
        capture(block, ch);
    }
}

/// The device's default config, or one with `channels` and `rate` where it has them (an
/// unsupported rate gives the default rate).
fn pick_config(device: &cpal::Device, channels: Option<u16>, rate: Option<u32>) -> Result<SupportedStreamConfig, SinkError> {
    let default = known_rate(device.default_output_config(), device.supported_output_configs().ok().map(|c| c.collect()))?;
    let want = channels.unwrap_or(default.channels());
    if want == default.channels() && rate.is_none_or(|r| r == default.sample_rate()) {
        return Ok(default);
    }
    let ranges: Vec<_> = device.supported_output_configs().map(|c| c.collect()).unwrap_or_default();
    let at = |rate: u32| {
        let fits = |c: &&cpal::SupportedStreamConfigRange| c.channels() == want && c.sample_format() == default.sample_format() && c.contains_rate(rate);
        ranges.iter().find(fits).map(|c| c.with_sample_rate(rate))
    };
    Ok(rate.and_then(at).or_else(|| at(default.sample_rate())).unwrap_or(default))
}

fn start_stream(name: &str, device: cpal::Device, buffer_frames: u32, channels: Option<u16>, sample_rate: Option<u32>, mut render: RenderFn, lost: Arc<AtomicBool>) -> Started {
    tracing::info!(device = name, "opening output stream");
    let supported = pick_config(&device, channels, sample_rate)?;
    let fixed = matches!(supported.buffer_size(), SupportedBufferSize::Range { min, max } if (*min..=*max).contains(&buffer_frames));
    let config = StreamConfig {
        channels: supported.channels(),
        sample_rate: supported.sample_rate(),
        buffer_size: if fixed { BufferSize::Fixed(buffer_frames) } else { BufferSize::Default },
    };
    let on_error = move |e: cpal::Error| {
        // Only atomics here: this may run on a device thread.
        if matches!(e.kind(), ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated) {
            lost.store(true, Relaxed);
        }
    };
    let ch = config.channels as usize;
    let mut scratch = vec![0.0f32; SCRATCH_FRAMES * ch]; // owned by the callback; never resized
    let built = match supported.sample_format() {
        SampleFormat::F32 => device.build_output_stream(config, move |out: &mut [f32], _: &_| render(out), on_error, None),
        SampleFormat::I16 => device.build_output_stream(
            config,
            move |out: &mut [i16], _: &_| render_converted(&mut render, &mut scratch, out, |s| (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16),
            on_error,
            None,
        ),
        SampleFormat::U16 => device.build_output_stream(
            config,
            move |out: &mut [u16], _: &_| render_converted(&mut render, &mut scratch, out, |s| ((s.clamp(-1.0, 1.0) + 1.0) * 32767.5) as u16),
            on_error,
            None,
        ),
        SampleFormat::I32 => device.build_output_stream(
            config,
            move |out: &mut [i32], _: &_| render_converted(&mut render, &mut scratch, out, |s| (s.clamp(-1.0, 1.0) as f64 * i32::MAX as f64) as i32),
            on_error,
            None,
        ),
        SampleFormat::I24 => device.build_output_stream(
            config,
            move |out: &mut [cpal::I24], _: &_| {
                render_converted(&mut render, &mut scratch, out, |s| cpal::I24::new((s.clamp(-1.0, 1.0) * 8_388_607.0) as i32).unwrap_or_default())
            },
            on_error,
            None,
        ),
        SampleFormat::F64 => device.build_output_stream(config, move |out: &mut [f64], _: &_| render_converted(&mut render, &mut scratch, out, |s| s as f64), on_error, None),
        other => return Err(SinkError::Open(format!("unsupported sample format {other}"))),
    };
    let stream = built.map_err(|e| SinkError::Open(e.to_string()))?;
    tracing::info!(device = name, format = %supported.sample_format(), channels = config.channels, rate = config.sample_rate, "stream built, starting");
    stream.play().map_err(|e| SinkError::Open(e.to_string()))?;
    Ok((stream, config.sample_rate, config.channels))
}

/// Renders into the f32 scratch in passes and converts into `out`. No allocation.
fn render_converted<T>(render: &mut RenderFn, scratch: &mut [f32], out: &mut [T], convert: impl Fn(f32) -> T) {
    for chunk in out.chunks_mut(scratch.len()) {
        let block = &mut scratch[..chunk.len()];
        render(block);
        for (o, s) in chunk.iter_mut().zip(block.iter()) {
            *o = convert(*s);
        }
    }
}

struct CpalSink {
    name: String,
    rate: u32,
    channels: u16,
    failed: Arc<AtomicBool>,
    /// Dropping it tells the stream thread to close the stream.
    close: Option<Sender<()>>,
    /// Disconnects once the stream thread has closed the stream.
    done: Receiver<()>,
}

impl Drop for CpalSink {
    /// Blocks until the native stream is closed: call it on a helper thread, never the engine's.
    fn drop(&mut self) {
        drop(self.close.take());
        let _ = self.done.recv();
    }
}

impl InputStream for CpalSink {
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn failed(&self) -> bool {
        self.failed.load(Relaxed)
    }
}

impl OutputSink for CpalSink {
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn name(&self) -> String {
        self.name.clone()
    }
    fn failed(&self) -> bool {
        self.failed.load(Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asio_is_listed_only_when_selected_or_asked_for() {
        assert!(lists(false, false, false));
        assert!(!lists(true, false, false));
        assert!(lists(true, true, false));
        assert!(lists(true, false, true));
    }

    #[test]
    fn unknown_host_falls_back_to_default() {
        let avail = cpal::available_hosts();
        assert_eq!(resolve_host("default", &avail), None);
        assert_eq!(resolve_host("NoSuchHost", &avail), None);
        let first = avail[0];
        assert_eq!(resolve_host(&first.name().to_lowercase(), &avail), Some(first));
        assert!(!select_host("NoSuchHost"));
        assert_eq!(selected_host(), cpal::default_host().id());
        assert!(select_host(first.name()));
        assert_eq!(selected_host(), first);
        select_host("default");
        assert_eq!(selected_host(), cpal::default_host().id());
    }

    #[test]
    fn qualified_names_name_their_host() {
        let hosts = ["WASAPI", "ASIO"];
        assert_eq!(split_host("ASIO: Dante Virtual Soundcard (x64)", &hosts), (Some(1), "Dante Virtual Soundcard (x64)"));
        assert_eq!(split_host("WASAPI: Speakers (Realtek)", &hosts), (Some(0), "Speakers (Realtek)"));
        for plain in ["Speakers", "ASIO4ALL v2", "ASIO:x", "Line: In", "MME: Speakers", ""] {
            assert_eq!(split_host(plain, &hosts), (None, plain));
        }
    }

    #[test]
    fn only_one_asio_driver_at_a_time() {
        assert_eq!(asio_conflict([].into_iter(), "Dante"), None);
        assert_eq!(asio_conflict(["Dante", "Dante"].into_iter(), "Dante"), None, "input and output of one driver");
        let why = asio_conflict(["Dante"].into_iter(), "Realtek").unwrap();
        assert!(why.contains("Realtek") && why.contains("Dante"), "{why}");
    }
}
