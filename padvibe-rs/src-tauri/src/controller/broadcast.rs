//! Broadcast: stream profiles (passwords in the OS keychain), live inputs, the Program fader and
//! talkover depth, per-pad Program sends, going live from the engine's Program tap and the
//! now-playing title. Streamer events arrive on a channel and are applied in `tick`; nothing
//! here waits on the network (a stop finishes on its own thread and hands the tap back).

use std::collections::VecDeque;
use std::sync::Mutex;

use crossbeam_channel::{unbounded, Sender};
use serde::{Deserialize, Serialize};

use super::*;
use super::record::RecordView;
use crate::audio::engine::InputInfo;
use crate::audio::program::InputConfig;
use crate::storage::broadcast::{InputRow, ProfileFormat, ProfileKind, ProfileRow, StreamProfile};
use crate::stream::{StreamConfig, StreamEvent, StreamEvents, StreamFormat, StreamKind, StreamState, Streamer};

const KEYCHAIN_SERVICE: &str = "PadVibe stream";
const DUCK_DB: f64 = -12.0;
/// The profile `autoConnect` goes live with: the last one that went live.
const LAST_PROFILE_KEY: &str = "streamProfileId";
const NO_PASSWORD: &str = "No password saved for this profile. Enter it and save the profile";
/// Entries kept in the broadcast log.
const LOG_MAX: usize = 200;
/// The send rate is averaged over this window.
const RATE_WINDOW: Duration = Duration::from_secs(5);

// ---- secrets ----

/// Where stream passwords live. Errors are shown to the user and never contain the secret.
pub trait SecretStore: Send + Sync {
    fn get(&self, id: &str) -> Result<Option<String>, String>;
    fn set(&self, id: &str, secret: &str) -> Result<(), String>;
    fn delete(&self, id: &str) -> Result<(), String>;
}

/// The OS keychain (macOS Keychain, Windows Credential Manager, Linux keyutils).
pub struct Keychain;

fn keychain_error(e: keyring::Error) -> String {
    // keyring's Display never includes the secret (BadEncoding prints no bytes).
    format!("The OS keychain is not available: {e}")
}

impl SecretStore for Keychain {
    fn get(&self, id: &str) -> Result<Option<String>, String> {
        match keyring::Entry::new(KEYCHAIN_SERVICE, id).and_then(|e| e.get_password()) {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(keychain_error(e)),
        }
    }
    fn set(&self, id: &str, secret: &str) -> Result<(), String> {
        keyring::Entry::new(KEYCHAIN_SERVICE, id).and_then(|e| e.set_password(secret)).map_err(keychain_error)
    }
    fn delete(&self, id: &str) -> Result<(), String> {
        match keyring::Entry::new(KEYCHAIN_SERVICE, id).and_then(|e| e.delete_credential()) {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(keychain_error(e)),
        }
    }
}

/// In-memory store for tests.
#[derive(Default)]
pub struct MemorySecrets(pub Mutex<HashMap<String, String>>);

impl SecretStore for MemorySecrets {
    fn get(&self, id: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap_or_else(|e| e.into_inner()).get(id).cloned())
    }
    fn set(&self, id: &str, secret: &str) -> Result<(), String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(id.into(), secret.into());
        Ok(())
    }
    fn delete(&self, id: &str) -> Result<(), String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
        Ok(())
    }
}

// ---- views and arguments (camelCase, the Shared contract) ----

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct StereoLevel {
    pub l: f32,
    pub r: f32,
}

impl From<[f32; 2]> for StereoLevel {
    fn from(v: [f32; 2]) -> Self {
        StereoLevel { l: v[0], r: v[1] }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamProfileView {
    #[serde(flatten)]
    pub profile: StreamProfile,
    pub has_password: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputView {
    pub id: i64,
    pub device_name: String,
    pub channels: (u16, Option<u16>),
    pub name: String,
    pub volume: f64,
    pub mute: bool,
    pub to_program: bool,
    pub monitor: bool,
    pub talkover: bool,
    pub level: StereoLevel,
    /// `ok` or `noSignal`.
    pub status: &'static str,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BroadcastView {
    /// `idle`, `connecting`, `live` or `reconnecting`.
    pub state: &'static str,
    pub profile_id: Option<i64>,
    pub error: Option<String>,
    pub elapsed_s: u64,
    pub listeners: Option<u32>,
    pub title: String,
    pub program_volume: f64,
    pub duck_db: f64,
    pub program_peak: StereoLevel,
    pub profiles: Vec<StreamProfileView>,
    pub inputs: Vec<InputView>,
    pub cue_device: Option<String>,
    pub cue_channels: Option<[u32; 2]>,
    pub auto_connect: bool,
    /// Measured send rate, averaged over the last 5 s; 0 while not live.
    pub kbps: f64,
    /// Since go-live (kept after stop until the next go-live), like `overruns` and `reconnects`.
    pub bytes_sent: u64,
    pub overruns: u64,
    pub reconnects: u32,
    /// When the current connection went live (ms since the Unix epoch).
    pub connected_at_ms: Option<u64>,
    /// Program ring fill at the latest stats (once a second; the streamer drains it every 10 ms).
    pub buffer_ms: f64,
    /// The last 200 entries, oldest first. Never holds a password.
    pub log: VecDeque<LogEntry>,
    pub record: RecordView,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LogEntry {
    /// ms since the Unix epoch.
    pub t: u64,
    /// `info`, `warn` or `error`.
    pub level: &'static str,
    pub msg: String,
}

/// `set_input`'s argument (the UI's `InputConfig`): `id` None creates; the volume is kept.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputArg {
    pub id: Option<i64>,
    pub device_name: String,
    pub channels: (u16, Option<u16>),
    pub name: String,
    pub mute: bool,
    pub to_program: bool,
    pub monitor: bool,
    pub talkover: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct InputDeviceView {
    pub name: String,
    pub channels: u16,
}

// ---- state ----

enum Msg {
    Stream(u64, StreamEvent),
    /// A stopped streamer's Program ring, for the tap generation it was taken from.
    Tap(u64, rtrb::Consumer<f32>),
}

struct Fwd {
    gen: u64,
    tx: Sender<Msg>,
}

impl StreamEvents for Fwd {
    fn emit(&self, ev: StreamEvent) {
        let _ = self.tx.send(Msg::Stream(self.gen, ev));
    }
}

/// The profile on air, or waiting for a Program tap to go on air. No `Debug`: it holds the password.
struct Live {
    id: i64,
    cfg: StreamConfig,
    password: String,
}

pub(super) struct Broadcast {
    profiles: Vec<ProfileRow>,
    inputs: Vec<InputRow>,
    program_volume: f64,
    duck_db: f64,
    auto_connect: bool,
    cue_device: Option<String>,
    cue_channels: Option<[u32; 2]>,
    secrets: Arc<dyn SecretStore>,

    /// The Program ring while no streamer holds it. `tap_gen` moves with every new tap.
    tap: Option<rtrb::Consumer<f32>>,
    tap_rate: u32,
    tap_gen: u64,
    live: Option<Live>,
    streamer: Option<Streamer>,
    /// Events of older streamers are ignored.
    stream_gen: u64,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,

    state: StreamState,
    error: Option<String>,
    elapsed_s: u64,
    listeners: Option<u32>,
    auto_title: String,
    manual_title: String,
    program_peak: [f32; 2],
    input_meters: Vec<InputInfo>,
    last_sent: Option<BroadcastView>,
    last_emit: Option<Instant>,

    /// Log times: the wall clock at load, moved on by the injected clock.
    clock: Arc<dyn Clock>,
    epoch: (Instant, u64),
    log: VecDeque<LogEntry>,
    /// Totals since go-live; `stream_*` are the current streamer's own counts (from its start).
    bytes_sent: u64,
    overruns: u64,
    stream_bytes: u64,
    stream_overruns: u64,
    /// (time, `bytes_sent`) at each stats event inside `RATE_WINDOW`.
    rate: VecDeque<(Instant, u64)>,
    reconnects: u32,
    connected_at_ms: Option<u64>,
    /// Program ring fill in samples (both channels).
    buffered: u64,
}

impl Broadcast {
    /// The headphone device and channel pair.
    pub(super) fn cue(&self) -> (Option<String>, Option<[u32; 2]>) {
        (self.cue_device.clone(), self.cue_channels)
    }

    pub(super) fn load(storage: &Storage, clock: Arc<dyn Clock>) -> Result<Broadcast, StorageError> {
        let get = |k: &str| storage.get_setting(k).ok().flatten();
        let num = |k: &str| get(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
        let (tx, rx) = unbounded();
        Ok(Broadcast {
            profiles: storage.load_stream_profiles()?,
            inputs: storage.load_inputs()?,
            program_volume: num("programVolume").map_or(1.0, |v| v.clamp(0.0, 1.0)),
            duck_db: num("duckDb").map_or(DUCK_DB, |v| v.clamp(-30.0, 0.0)),
            auto_connect: get("autoConnect").as_deref() == Some("true"),
            cue_device: get("cueDevice").filter(|v| !v.is_empty()),
            cue_channels: get("cueChannels").and_then(|v| outputs::parse_pair(&v)),
            secrets: Arc::new(Keychain),
            tap: None,
            tap_rate: 0,
            tap_gen: 0,
            live: None,
            streamer: None,
            stream_gen: 0,
            tx,
            rx,
            state: StreamState::Idle,
            error: None,
            elapsed_s: 0,
            listeners: None,
            auto_title: String::new(),
            manual_title: String::new(),
            program_peak: [0.0; 2],
            input_meters: Vec::new(),
            last_sent: None,
            last_emit: None,
            epoch: (clock.now(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)),
            clock,
            log: VecDeque::new(),
            bytes_sent: 0,
            overruns: 0,
            stream_bytes: 0,
            stream_overruns: 0,
            rate: VecDeque::new(),
            reconnects: 0,
            connected_at_ms: None,
            buffered: 0,
        })
    }

    fn wall_ms(&self) -> u64 {
        self.epoch.1 + self.clock.now().saturating_duration_since(self.epoch.0).as_millis() as u64
    }

    /// Callers never pass a password: messages carry `host:port/mount` at most.
    fn log(&mut self, level: &'static str, msg: String) {
        if self.log.len() == LOG_MAX {
            self.log.pop_front();
        }
        let t = self.wall_ms();
        self.log.push_back(LogEntry { t, level, msg });
    }

    fn place(&self) -> String {
        self.live.as_ref().map_or_else(String::new, |l| l.cfg.place())
    }

    /// Every state change goes through here (logged; `live` must still be set for `Idle`).
    fn set_state(&mut self, s: StreamState) {
        if s == self.state {
            return;
        }
        let place = self.place();
        let (level, msg) = match s {
            StreamState::Connecting => ("info", format!("Connecting to {place}")),
            StreamState::Live => ("info", format!("Live on {place}")),
            StreamState::Reconnecting => ("warn", format!("Reconnecting to {place}")),
            StreamState::Idle => ("info", format!("Off air: {place}")),
        };
        self.log(level, msg);
        if s == StreamState::Reconnecting {
            self.reconnects += 1;
        }
        self.connected_at_ms = (s == StreamState::Live).then(|| self.wall_ms());
        if s != StreamState::Live {
            self.rate.clear();
            self.buffered = 0;
        }
        self.state = s;
    }

    fn title(&self) -> String {
        if self.manual_title.is_empty() { self.auto_title.clone() } else { self.manual_title.clone() }
    }

    fn profile(&self, id: i64) -> CtlResult<&ProfileRow> {
        self.profiles.iter().find(|p| p.profile.id == Some(id)).ok_or(CtlError::InvalidIndex)
    }

    fn password(&self, row: &ProfileRow) -> CtlResult<Option<String>> {
        match &row.secret_ref {
            Some(r) => self.secrets.get(r).map_err(CtlError::Broadcast),
            None => Ok(None),
        }
    }

    /// Stops the streamer on its own thread (the encoder flush may wait on the network); the
    /// ring comes back through `Msg::Tap`.
    fn stop_streamer(&mut self) {
        let Some(mut s) = self.streamer.take() else { return };
        self.stream_gen += 1;
        let (tx, gen) = (self.tx.clone(), self.tap_gen);
        let spawned = std::thread::Builder::new().name("stream-stop".into()).spawn(move || {
            if let Some(c) = s.stop() {
                let _ = tx.send(Msg::Tap(gen, c));
            }
        });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "cannot spawn the stream stop thread");
        }
    }

    fn reset_live_stats(&mut self) {
        self.elapsed_s = 0;
        self.listeners = None;
    }
}

fn state_name(s: StreamState) -> &'static str {
    match s {
        StreamState::Idle => "idle",
        StreamState::Connecting => "connecting",
        StreamState::Live => "live",
        StreamState::Reconnecting => "reconnecting",
    }
}

/// Accepts what people paste from a server page (`http://host:8001/main`): drops the scheme and
/// anything after the host. `https://` also means TLS.
fn clean_host(raw: &str) -> (String, Option<bool>) {
    let raw = raw.trim();
    let (rest, tls) = match raw.split_once("://") {
        Some((scheme, rest)) => (rest, Some(scheme.eq_ignore_ascii_case("https"))),
        None => (raw, None),
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = match host.rsplit_once(':') {
        Some((h, port)) if port.chars().all(|c| c.is_ascii_digit()) && !h.contains(':') => h,
        _ => host,
    };
    (host.to_string(), tls)
}

fn to_config(p: &StreamProfile) -> StreamConfig {
    let (host, scheme_tls) = clean_host(&p.host);
    StreamConfig {
        kind: match p.kind {
            ProfileKind::LibretimeMain => StreamKind::LibretimeMain,
            ProfileKind::LibretimeShow => StreamKind::LibretimeShow,
            ProfileKind::Icecast => StreamKind::Icecast,
        },
        host,
        port: p.port,
        mount: p.mount.trim().to_string(),
        user: p.user.trim().to_string(),
        tls: scheme_tls.unwrap_or(p.tls),
        format: match p.format {
            ProfileFormat::Mp3 => StreamFormat::Mp3,
            ProfileFormat::Opus => StreamFormat::Opus,
        },
        bitrate: p.bitrate,
        sample_rate: p.sample_rate,
        channels: p.channels,
        name: p.name_tag.clone(),
        description: p.description.clone(),
        genre: p.genre.clone(),
        public: p.public,
    }
}

fn input_config(i: &InputRow) -> InputConfig {
    InputConfig {
        id: i.id as u64,
        device_name: i.device_name.clone(),
        channels: i.channels,
        volume: gain(i.volume),
        mute: i.mute,
        to_program: i.to_program,
        monitor: i.monitor,
        talkover: i.talkover,
    }
}

/// A keychain entry name nobody had before (ids can be reused after a database reset).
fn new_secret_ref() -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("profile-{nanos}")
}

impl Controller {
    /// Tests swap the OS keychain for `MemorySecrets`.
    pub fn set_secret_store(&mut self, secrets: Arc<dyn SecretStore>) {
        self.broadcast.secrets = secrets;
    }

    /// Program fader, talkover depth and inputs to a (new) engine; a tap is asked for again when
    /// one is held or wanted (the old engine's ring is dead).
    pub(super) fn apply_broadcast_to_engine(&mut self) {
        let b = &mut self.broadcast;
        if b.streamer.is_some() {
            b.log("info", "Engine restarted: the stream moves to the new Program tap".into());
        }
        self.engine.set_program_volume(gain(b.program_volume));
        self.engine.set_duck_db(b.duck_db as f32);
        for i in &b.inputs {
            self.engine.set_input(input_config(i));
        }
        if b.tap.is_some() || b.live.is_some() {
            b.tap = None;
            b.tap_gen += 1;
            b.stop_streamer();
            self.try_start_stream();
        }
        self.record_on_new_engine();
    }

    /// `ProgramTapReady`: the main device opened or changed. Take the new ring; a live stream
    /// moves to it (the streamer restarts and reconnects).
    pub(super) fn program_tap_ready(&mut self) {
        self.record_tap_ready();
        let Some((c, rate)) = self.engine.program_tap() else { return };
        let b = &mut self.broadcast;
        if b.streamer.is_some() {
            b.log("info", format!("Program tap re-taken at {rate} Hz: the stream restarts"));
        }
        b.tap_gen += 1;
        b.stop_streamer();
        b.tap = Some(c);
        b.tap_rate = rate;
        self.try_start_stream();
    }

    /// Starts the streamer when a profile is waiting to go live and the ring is here.
    fn try_start_stream(&mut self) {
        let b = &mut self.broadcast;
        if b.streamer.is_some() {
            return;
        }
        let Some(live) = &b.live else { return };
        if b.tap.is_none() {
            // None: the engine opens the main device and `ProgramTapReady` follows.
            let Some((c, rate)) = self.engine.program_tap() else { return };
            b.tap_gen += 1;
            b.tap = Some(c);
            b.tap_rate = rate;
        }
        let consumer = b.tap.take().expect("checked above");
        b.stream_gen += 1;
        (b.stream_bytes, b.stream_overruns) = (0, 0);
        let mut s = Streamer::new();
        s.set_title(b.title());
        let events = Arc::new(Fwd { gen: b.stream_gen, tx: b.tx.clone() });
        match s.start(live.cfg.clone(), live.password.clone(), consumer, b.tap_rate, events) {
            Ok(()) => b.streamer = Some(s),
            Err(e) => {
                b.tap = Some(e.consumer);
                b.log("error", e.message.clone());
                b.error = Some(e.message);
                b.set_state(StreamState::Idle);
                b.live = None;
            }
        }
        self.dirty = true;
    }

    // ---- inputs and Program ----

    pub fn list_input_devices(&self) -> Vec<InputDeviceView> {
        self.engine.input_devices().into_iter().map(|d| InputDeviceView { name: d.name, channels: d.channels }).collect()
    }

    /// Creates (`id` None) or replaces an input (keeping its volume); returns its id.
    pub fn set_input(&mut self, arg: InputArg) -> CtlResult<i64> {
        let device_name = arg.device_name.trim().to_string();
        if device_name.is_empty() || arg.channels.1 == Some(arg.channels.0) {
            return Err(CtlError::InvalidValue);
        }
        let name = match arg.name.trim() {
            "" => device_name.clone(),
            n => n.to_string(),
        };
        let volume = match arg.id {
            Some(id) => self.broadcast.inputs.iter().find(|i| i.id == id).ok_or(CtlError::InvalidIndex)?.volume,
            None => 1.0,
        };
        let mut row = InputRow {
            id: arg.id.unwrap_or(0),
            device_name,
            channels: arg.channels,
            name,
            volume,
            mute: arg.mute,
            to_program: arg.to_program,
            monitor: arg.monitor,
            talkover: arg.talkover,
        };
        row.id = self.storage.save_input(&row).map_err(|e| CtlError::Broadcast(format!("Could not save: {e}")))?;
        self.engine.set_input(input_config(&row));
        let inputs = &mut self.broadcast.inputs;
        match inputs.iter_mut().find(|i| i.id == row.id) {
            Some(i) => *i = row.clone(),
            None => inputs.push(row.clone()),
        }
        self.dirty = true;
        Ok(row.id)
    }

    pub fn remove_input(&mut self, id: i64) -> CtlResult {
        let at = self.broadcast.inputs.iter().position(|i| i.id == id).ok_or(CtlError::InvalidIndex)?;
        self.saved("an input", self.storage.delete_input(id));
        self.engine.remove_input(id as u64);
        self.broadcast.inputs.remove(at);
        self.dirty = true;
        Ok(())
    }

    /// `v` is a fader position (clamped to 0..=1).
    pub fn set_input_volume(&mut self, id: i64, v: f64) -> CtlResult {
        let v = finite(v)?.clamp(0.0, 1.0);
        let i = self.broadcast.inputs.iter_mut().find(|i| i.id == id).ok_or(CtlError::InvalidIndex)?;
        i.volume = v;
        let row = i.clone();
        self.engine.set_input(input_config(&row));
        // ponytail: one write per change; throttle like pad volumes if MIDI ever drives it.
        self.saved("an input", self.storage.save_input(&row).map(drop));
        self.dirty = true;
        Ok(())
    }

    /// `v` is a fader position (clamped to 0..=1); saved as `programVolume`.
    pub fn set_program_volume(&mut self, v: f64) -> CtlResult {
        let v = finite(v)?.clamp(0.0, 1.0);
        self.broadcast.program_volume = v;
        self.engine.set_program_volume(gain(v));
        self.saved("settings", self.storage.set_setting("programVolume", &v.to_string()));
        self.dirty = true;
        Ok(())
    }

    /// A pad's Program send (`volume` a fader position); applies live to its voices.
    pub fn set_pad_program(&mut self, i: usize, on: bool, volume: f64) -> CtlResult {
        let volume = finite(volume)?.clamp(0.0, 1.0);
        let pad = self.edit_pad(i, |p| {
            p.send_program = on;
            p.program_volume = volume;
        })?;
        if let Some(path) = &pad.path {
            self.engine.set_program_send(path, on, gain(volume));
        }
        Ok(())
    }

    // ---- profiles ----

    /// Creates (`id` None) or updates a profile; returns its id. `password` None keeps the
    /// stored one, `""` removes it. The password goes to the keychain before the row is written.
    pub fn stream_profile_save(&mut self, profile: StreamProfile, password: Option<String>) -> CtlResult<i64> {
        if profile.name.trim().is_empty() {
            return Err(CtlError::EmptyName);
        }
        let mut profile = profile;
        let cfg = to_config(&profile);
        cfg.validate().map_err(CtlError::Broadcast)?;
        profile.host = cfg.host.clone();
        profile.tls = cfg.tls;
        let old_ref = match profile.id {
            Some(id) => self.broadcast.profile(id)?.secret_ref.clone(),
            None => None,
        };
        let secret_ref = match password.as_deref() {
            None => old_ref,
            Some("") => {
                if let Some(r) = &old_ref {
                    self.broadcast.secrets.delete(r).map_err(CtlError::Broadcast)?;
                }
                None
            }
            Some(p) => {
                let r = old_ref.unwrap_or_else(new_secret_ref);
                self.broadcast.secrets.set(&r, p).map_err(CtlError::Broadcast)?;
                Some(r)
            }
        };
        let mut row = ProfileRow { profile: StreamProfile { name: profile.name.trim().to_string(), ..profile }, secret_ref };
        let id = self.storage.save_stream_profile(&row).map_err(|e| CtlError::Broadcast(format!("Could not save: {e}")))?;
        row.profile.id = Some(id);
        let profiles = &mut self.broadcast.profiles;
        match profiles.iter_mut().find(|p| p.profile.id == Some(id)) {
            Some(p) => *p = row,
            None => profiles.push(row),
        }
        self.dirty = true;
        Ok(id)
    }

    /// Stops the stream first if this profile is on air.
    pub fn stream_profile_delete(&mut self, id: i64) -> CtlResult {
        let row = self.broadcast.profile(id)?.clone();
        if self.broadcast.live.as_ref().is_some_and(|l| l.id == id) {
            self.stream_stop();
        }
        if let Some(r) = &row.secret_ref {
            if let Err(e) = self.broadcast.secrets.delete(r) {
                tracing::warn!(error = %e, "could not remove a stream password from the keychain");
            }
        }
        self.saved("a stream profile", self.storage.delete_stream_profile(id));
        self.broadcast.profiles.retain(|p| p.profile.id != Some(id));
        self.dirty = true;
        Ok(())
    }

    /// What `stream_profile_test` connects with: the validated config and the password given,
    /// or the stored one for a saved profile. The probe itself runs outside the controller lock.
    pub fn stream_profile_target(&self, profile: &StreamProfile, password: Option<String>) -> CtlResult<(StreamConfig, String)> {
        let cfg = to_config(profile);
        cfg.validate().map_err(CtlError::Broadcast)?;
        let password = match (password, profile.id) {
            (Some(p), _) if !p.is_empty() => Some(p),
            (_, Some(id)) => self.broadcast.password(self.broadcast.profile(id)?)?,
            _ => None,
        };
        Ok((cfg, password.ok_or_else(|| CtlError::Broadcast("Enter the password first".into()))?))
    }

    // ---- going live ----

    /// Explicit only (or `autoConnect` at launch). Fails at once on a bad profile or a missing
    /// password; connection trouble shows up as `broadcast.error` while it retries.
    pub fn stream_go_live(&mut self, id: i64) -> CtlResult {
        let r = self.go_live(id);
        if let Err(e) = &r {
            self.broadcast.log("error", format!("Go live failed: {e}"));
            self.dirty = true;
        }
        r
    }

    fn go_live(&mut self, id: i64) -> CtlResult {
        if self.broadcast.live.is_some() {
            return Err(CtlError::Broadcast("Already on air. Stop the stream first".into()));
        }
        let row = self.broadcast.profile(id)?;
        let cfg = to_config(&row.profile);
        cfg.validate().map_err(CtlError::Broadcast)?;
        let password = self.broadcast.password(row)?.ok_or_else(|| CtlError::Broadcast(NO_PASSWORD.into()))?;
        self.saved("settings", self.storage.set_setting(LAST_PROFILE_KEY, &id.to_string()));
        let name = row.profile.name.clone();
        let b = &mut self.broadcast;
        b.log("info", format!("Go live: {name}"));
        b.live = Some(Live { id, cfg, password });
        b.set_state(StreamState::Connecting);
        b.error = None;
        b.reset_live_stats();
        (b.bytes_sent, b.overruns, b.reconnects) = (0, 0, 0);
        self.try_start_stream();
        self.dirty = true;
        Ok(())
    }

    /// Off air. The encoder flushes on its own thread.
    pub fn stream_stop(&mut self) {
        let b = &mut self.broadcast;
        b.log("info", "Stop requested".into());
        b.set_state(StreamState::Idle);
        b.live = None;
        b.stop_streamer();
        b.reset_live_stats();
        self.dirty = true;
    }

    /// Manual now-playing title; empty goes back to the automatic one.
    pub fn stream_set_title(&mut self, text: &str) {
        let old = self.broadcast.title();
        self.broadcast.manual_title = text.trim().to_string();
        self.push_title(old);
    }

    /// The automatic title: the last started pad (or deck track).
    pub(crate) fn set_now_playing(&mut self, name: &str) {
        let old = self.broadcast.title();
        self.broadcast.auto_title = name.to_string();
        self.push_title(old);
    }

    fn push_title(&mut self, old: String) {
        let b = &mut self.broadcast;
        let t = b.title();
        if t != old {
            b.log("info", if t.is_empty() { "Title cleared".into() } else { format!("Title: {t}") });
        }
        if let Some(s) = &b.streamer {
            s.set_title(b.title());
        }
        self.dirty = true;
    }

    /// At launch: goes live with the last used profile when `autoConnect` is on.
    pub fn auto_connect(&mut self) {
        if !self.broadcast.auto_connect {
            return;
        }
        let id = self.storage.get_setting(LAST_PROFILE_KEY).ok().flatten().and_then(|v| v.parse().ok());
        let r = match id {
            Some(id) => {
                self.broadcast.log("info", format!("Auto-connect: going live with profile {id}"));
                self.stream_go_live(id)
            }
            None => Err(CtlError::Broadcast("No stream profile has gone live yet".into())),
        };
        if let Err(e) = r {
            tracing::warn!(error = %e, "auto-connect failed");
            self.broadcast.log("error", format!("Auto-connect failed: {e}"));
            self.emitter.notice(&format!("Auto-connect failed: {e}"));
        }
    }

    /// A `stream_profile_test` result (the probe runs outside the controller lock).
    pub fn stream_profile_tested(&mut self, name: &str, result: &Result<String, String>) {
        let (level, msg) = match result {
            Ok(m) => ("info", format!("Test {name}: {m}")),
            Err(e) => ("error", format!("Test {name} failed: {e}")),
        };
        self.broadcast.log(level, msg);
        self.dirty = true;
    }

    pub fn broadcast_log_clear(&mut self) {
        self.broadcast.log.clear();
        self.dirty = true;
    }

    // ---- settings ----

    /// The broadcast keys of `set_setting` (deck keys are `set_deck_setting`'s); None for others.
    pub(super) fn set_broadcast_setting(&mut self, key: &str, value: &str) -> Option<CtlResult> {
        let num = || value.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or(CtlError::InvalidValue);
        let flag = || value.parse::<bool>().map_err(|_| CtlError::InvalidValue);
        if let Some(r) = self.set_record_setting(key, value) {
            return Some(r);
        }
        let b = &mut self.broadcast;
        let stored: CtlResult<String> = match key {
            "programVolume" => return Some(num().and_then(|v| self.set_program_volume(v))),
            "duckDb" => num().map(|db| {
                b.duck_db = db.clamp(-30.0, 0.0);
                self.engine.set_duck_db(b.duck_db as f32);
                b.duck_db.to_string()
            }),
            "autoConnect" => flag().map(|on| {
                b.auto_connect = on;
                on.to_string()
            }),
            "cueDevice" => {
                b.cue_device = (!value.is_empty() && value != "null").then(|| value.to_string());
                Ok(b.cue_device.clone().unwrap_or_default())
            }
            "cueChannels" => match value {
                "" | "null" => {
                    b.cue_channels = None;
                    Ok(String::new())
                }
                v => outputs::parse_pair(v).ok_or(CtlError::InvalidValue).map(|p| {
                    b.cue_channels = Some(p);
                    format!("{},{}", p[0], p[1])
                }),
            },
            _ => return None,
        };
        let r = stored.map(|v| self.saved("settings", self.storage.set_setting(key, &v)));
        if r.is_ok() {
            if key.starts_with("cue") {
                self.apply_cue();
            }
            self.dirty = true;
        }
        Some(r)
    }

    // ---- tick ----

    /// Program and input meters from the engine snapshot (`refresh_from_engine`).
    pub(super) fn broadcast_meters(&mut self, peak: [f32; 2], inputs: &[InputInfo]) {
        self.broadcast.program_peak = peak;
        if self.broadcast.input_meters != inputs {
            if self.broadcast.input_meters.iter().map(|i| i.ok).ne(inputs.iter().map(|i| i.ok)) {
                let b = &mut self.broadcast;
                for m in inputs {
                    if m.ok == b.input_meters.iter().find(|o| o.id == m.id).is_some_and(|o| o.ok) {
                        continue;
                    }
                    let name = b.inputs.iter().find(|i| i.id as u64 == m.id).map_or_else(|| m.id.to_string(), |i| i.name.clone());
                    if m.ok {
                        b.log("info", format!("Input {name}: device ok"));
                    } else {
                        b.log("warn", format!("Input {name}: device lost"));
                    }
                }
                self.dirty = true;
            }
            self.broadcast.input_meters = inputs.to_vec();
        }
    }

    /// Applies streamer events and returned rings, then sends `broadcast` when it changed (at
    /// most 30 times a second).
    pub(super) fn tick_broadcast(&mut self, now: Instant) {
        while let Ok(m) = self.broadcast.rx.try_recv() {
            self.on_stream_msg(m);
        }
        self.tick_record();
        let b = &self.broadcast;
        if since(now, b.last_emit) < STATE_EVERY {
            return;
        }
        let view = self.broadcast_view();
        if self.broadcast.last_sent.as_ref() != Some(&view) {
            self.emitter.broadcast(&view);
            self.broadcast.last_sent = Some(view);
            self.broadcast.last_emit = Some(now);
        }
    }

    fn on_stream_msg(&mut self, m: Msg) {
        let b = &mut self.broadcast;
        match m {
            Msg::Tap(gen, c) => {
                if gen == b.tap_gen && b.tap.is_none() && b.streamer.is_none() {
                    b.tap = Some(c);
                    self.try_start_stream();
                }
            }
            Msg::Stream(gen, _) if gen != b.stream_gen => {}
            Msg::Stream(_, ev) => match ev {
                StreamEvent::State(s) => {
                    b.set_state(s);
                    if s == StreamState::Live {
                        b.error = None;
                    }
                    if s == StreamState::Idle {
                        // The worker gave up by itself (a fatal error): its thread is ending.
                        if let Some(c) = b.streamer.take().and_then(|mut st| st.stop()) {
                            b.tap = Some(c);
                        }
                        b.live = None;
                        b.reset_live_stats();
                    }
                    self.dirty = true;
                }
                StreamEvent::Error(msg) => {
                    tracing::warn!(error = %msg, "stream");
                    b.log("error", msg.clone());
                    b.error = Some(msg);
                    self.dirty = true;
                }
                StreamEvent::Stats { elapsed_s, bytes_sent, overruns, buffered } => {
                    b.elapsed_s = elapsed_s;
                    b.bytes_sent += bytes_sent.saturating_sub(b.stream_bytes);
                    b.stream_bytes = bytes_sent;
                    if overruns > b.stream_overruns {
                        b.overruns += overruns - b.stream_overruns;
                        b.stream_overruns = overruns;
                        b.log("warn", format!("Program buffer overrun ({} so far)", b.overruns));
                    }
                    b.buffered = buffered;
                    let now = b.clock.now();
                    b.rate.push_back((now, b.bytes_sent));
                    while b.rate.front().is_some_and(|&(t, _)| now.saturating_duration_since(t) > RATE_WINDOW) {
                        b.rate.pop_front();
                    }
                }
                StreamEvent::Listeners(n) => b.listeners = Some(n),
            },
        }
    }

    pub(super) fn broadcast_log(&mut self, level: &'static str, msg: String) {
        self.broadcast.log(level, msg);
        self.dirty = true;
    }

    pub fn broadcast_view(&self) -> BroadcastView {
        let b = &self.broadcast;
        BroadcastView {
            state: state_name(b.state),
            profile_id: b.live.as_ref().map(|l| l.id),
            error: b.error.clone(),
            elapsed_s: b.elapsed_s,
            listeners: b.listeners,
            title: b.title(),
            program_volume: b.program_volume,
            duck_db: b.duck_db,
            program_peak: b.program_peak.into(),
            profiles: b
                .profiles
                .iter()
                .map(|p| StreamProfileView { profile: p.profile.clone(), has_password: p.secret_ref.is_some() })
                .collect(),
            inputs: b
                .inputs
                .iter()
                .map(|i| {
                    let m = b.input_meters.iter().find(|m| m.id == i.id as u64);
                    InputView {
                        id: i.id,
                        device_name: i.device_name.clone(),
                        channels: i.channels,
                        name: i.name.clone(),
                        volume: i.volume,
                        mute: i.mute,
                        to_program: i.to_program,
                        monitor: i.monitor,
                        talkover: i.talkover,
                        level: m.map_or_else(StereoLevel::default, |m| m.level.into()),
                        status: if m.is_some_and(|m| m.ok) { "ok" } else { "noSignal" },
                    }
                })
                .collect(),
            cue_device: b.cue_device.clone(),
            cue_channels: b.cue_channels,
            auto_connect: b.auto_connect,
            kbps: kbps(&b.rate),
            bytes_sent: b.bytes_sent,
            overruns: b.overruns,
            reconnects: b.reconnects,
            connected_at_ms: b.connected_at_ms,
            buffer_ms: if b.tap_rate > 0 { b.buffered as f64 / 2.0 * 1000.0 / b.tap_rate as f64 } else { 0.0 },
            // ponytail: cloned on every view (<=30 Hz, 200 short entries); send deltas if it shows.
            log: b.log.clone(),
            record: self.record.view(),
        }
    }
}

/// kbit/s between the oldest and newest (time, total bytes) samples.
fn kbps(rate: &VecDeque<(Instant, u64)>) -> f64 {
    match (rate.front(), rate.back()) {
        (Some(&(t0, b0)), Some(&(t1, b1))) if t1 > t0 => b1.saturating_sub(b0) as f64 * 8.0 / 1000.0 / (t1 - t0).as_secs_f64(),
        _ => 0.0,
    }
}

#[cfg(test)]
mod host_tests {
    use std::collections::VecDeque;
    use std::time::{Duration, Instant};

    use super::{clean_host, kbps};

    #[test]
    fn kbps_averages_the_window() {
        let t = Instant::now();
        let s = |secs: u64, bytes: u64| (t + Duration::from_secs(secs), bytes);
        assert_eq!(kbps(&VecDeque::new()), 0.0);
        assert_eq!(kbps(&VecDeque::from([s(0, 1000)])), 0.0, "one sample is no rate");
        // 16000 bytes/s for 4 s = 128 kbit/s.
        assert_eq!(kbps(&VecDeque::from([s(1, 16_000), s(3, 48_000), s(5, 80_000)])), 128.0);
    }

    #[test]
    fn strips_scheme_port_and_path() {
        assert_eq!(clean_host("http://air.peaceradio.com"), ("air.peaceradio.com".into(), Some(false)));
        assert_eq!(clean_host("https://a.b:8001/main"), ("a.b".into(), Some(true)));
        assert_eq!(clean_host(" air.peaceradio.com:8001 "), ("air.peaceradio.com".into(), None));
        assert_eq!(clean_host("user@h.example/x"), ("h.example".into(), None));
    }
}
