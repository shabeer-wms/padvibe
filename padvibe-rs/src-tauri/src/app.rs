//! Boots the core (storage, engine, controller, tick thread) and wires it into Tauri.
//! `boot` needs no window, so tests run it on a null audio device.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tauri::{Manager, RunEvent};

use crate::api::diagnostics::PortStatus;
use crate::audio::cpal_sink::CpalSinkFactory;
use crate::audio::engine::{Engine, EngineSettings};
use crate::audio::sink::SinkFactory;
use crate::clock::SystemClock;
use crate::controller::{apply_stored_audio_host, stored_buffer_frames, stored_sample_rate, Controller};
use crate::events::{Outbox, TauriEmitter, Throttle, LEVELS_EVERY};
use crate::midi::{MidiPorts, MidirPorts};
use crate::snapshot::Emitter;
use crate::storage::library::Library;
use crate::storage::Storage;
use crate::{commands, hotkeys, logging, menu, paths, signals, windows};

const TICK: Duration = Duration::from_millis(20);
const NOT_STARTED: &str = "not started in this build";

/// The running core. Commands reach the controller through `with`; after `shutdown` they get
/// an error instead.
pub struct Core {
    ctl: Mutex<Option<Controller>>,
    factory: Arc<dyn SinkFactory>,
    pub library: PathBuf,
    pub stop: Arc<AtomicBool>,
    ticker: Mutex<Option<JoinHandle<()>>>,
    /// The runtime of the HTTP API, timer socket and webhook (`api::start`).
    api: Mutex<Option<tokio::runtime::Runtime>>,
}

impl Core {
    /// Runs `f` under the controller lock. Keep `f` short: no file copies, no decoding.
    pub fn with<R>(&self, f: impl FnOnce(&mut Controller) -> R) -> Result<R, String> {
        let mut guard = self.ctl.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_mut().map(f).ok_or_else(|| "PadVibe is shutting down".to_string())
    }

    /// Starts a new engine with the stored buffer size and swaps it in. Blocks while the old
    /// engine closes its streams (up to its deadline): call it off the main thread.
    pub fn restart_engine(&self) -> Result<(), String> {
        let (buffer_frames, sample_rate) = self.with(|c| (c.buffer_frames(), c.sample_rate()))?;
        let engine = Engine::start(self.factory.clone(), EngineSettings { buffer_frames, sample_rate, ..Default::default() })
            .map_err(|e| e.to_string())?;
        let old = self.with(|c| c.replace_engine(engine))?;
        drop(old); // outside the lock
        tracing::info!(buffer_frames, "audio engine restarted");
        Ok(())
    }

    pub(crate) fn set_api(&self, rt: tokio::runtime::Runtime) {
        *self.api.lock().unwrap_or_else(|e| e.into_inner()) = Some(rt);
    }

    /// Stops the API servers and the tick, saves pending values, stops all audio and closes the
    /// streams. Idempotent.
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(rt) = self.api.lock().unwrap_or_else(|e| e.into_inner()).take() {
            rt.shutdown_timeout(Duration::from_millis(500)); // closes the listeners
        }
        if let Some(t) = self.ticker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = t.join();
        }
        let ctl = self.ctl.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(mut c) = ctl {
            c.flush_pending();
            c.stop_all();
            drop(c); // drops the engine (streams close, its thread is joined) and the streamer (flushed, joined)
            tracing::info!("shutdown complete");
        }
    }
}

/// Opens storage (or, when that fails, runs on an empty in-memory database and reports
/// `startupError`), starts the engine on `factory`, the controller and the 20 ms tick thread.
pub fn boot(
    dir: &Path,
    factory: Arc<dyn SinkFactory>,
    emitter: Arc<dyn Emitter>,
    midi: Option<Arc<dyn MidiPorts>>,
) -> Result<Arc<Core>, String> {
    let (storage, report, startup_error) = match Storage::open(dir) {
        Ok((s, r)) => (s, Some(r), None),
        Err(e) => {
            tracing::error!(error = %e, dir = %dir.display(), "cannot open the database");
            (Storage::in_memory().map_err(|e| e.to_string())?, None, Some(format!("Cannot open the PadVibe database: {e}")))
        }
    };
    apply_stored_audio_host(&storage); // before any engine opens a device
    let buffer_frames = stored_buffer_frames(&storage);
    let engine = Engine::start(factory.clone(), EngineSettings { buffer_frames, sample_rate: stored_sample_rate(&storage), ..Default::default() }).map_err(|e| e.to_string())?;
    let clock = Arc::new(SystemClock);
    let mut ctl = match Controller::new(storage, engine.clone(), engine.events(), emitter.clone(), clock.clone()) {
        Ok(c) => c,
        Err(e) => {
            tracing::error!(error = %e, "cannot load the database");
            let s = Storage::in_memory().map_err(|e| e.to_string())?;
            let mut c = Controller::new(s, engine.clone(), engine.events(), emitter.clone(), clock).map_err(|e| e.to_string())?;
            c.set_startup_error(Some(format!("Cannot load the PadVibe database: {e}")));
            c
        }
    };
    drop(engine); // the controller holds the only handle
    let library = paths::library_dir_in(dir);
    if let Some(msg) = &startup_error {
        ctl.set_startup_error(Some(msg.clone()));
    } else {
        ctl.set_library(Library::new(library.clone()));
    }
    if let Some(r) = report {
        ctl.set_upgrade_report(r.reset_pad_devices);
    }
    // `api::start` replaces this with the real status once the servers are bound.
    ctl.set_port_status(PortStatus::Unavailable(NOT_STARTED.into()), PortStatus::Unavailable(NOT_STARTED.into()));
    if let Some(ports) = midi {
        ctl.attach_midi(ports);
    }
    ctl.apply_stored_device();
    ctl.auto_connect();
    let s = ctl.state_snapshot();
    let bank = &s.banks[s.active_bank];
    let assigned: Vec<String> = bank
        .pads
        .iter()
        .filter_map(|p| p.path.as_ref().map(|_| format!("{}[{}]", p.name, p.keyboard_shortcut.as_deref().unwrap_or("-"))))
        .collect();
    tracing::info!(banks = s.banks.len(), bank = %bank.name, pads = bank.pads.len(), ?assigned, buffer_frames, "controller ready");

    let core = Arc::new(Core {
        ctl: Mutex::new(Some(ctl)),
        factory,
        library,
        stop: Arc::new(AtomicBool::new(false)),
        ticker: Mutex::new(None),
        api: Mutex::new(None),
    });
    let ticker = {
        let core = core.clone();
        std::thread::Builder::new()
            .name("padvibe-tick".into())
            .spawn(move || run_ticker(&core, &*emitter))
            .map_err(|e| e.to_string())?
    };
    *core.ticker.lock().unwrap_or_else(|e| e.into_inner()) = Some(ticker);
    Ok(core)
}

/// Ticks the controller every 20 ms; master levels go out at most 30 times a second.
fn run_ticker(core: &Core, emitter: &dyn Emitter) {
    let mut levels = Throttle::new(LEVELS_EVERY);
    while !core.stop.load(Ordering::Relaxed) {
        let started = Instant::now();
        let Ok(l) = core.with(|c| {
            c.tick();
            c.levels()
        }) else {
            return;
        };
        if levels.ready(Instant::now()) {
            emitter.levels(&l);
        }
        std::thread::sleep(TICK.saturating_sub(started.elapsed()));
    }
}

/// Debug hook (`PADVIBE_AUTOPLAY=1`): plays pad 0 once, 1.5 s after startup. The log then shows
/// `VoiceStarted` and `VoiceFinished` from the real device.
fn autoplay(core: Arc<Core>) {
    if std::env::var("PADVIBE_AUTOPLAY").as_deref() != Ok("1") {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        match core.with(|c| c.play_pad(0)) {
            Ok(Ok(())) => tracing::info!("autoplay: pad 0 triggered"),
            other => tracing::warn!(?other, "autoplay: could not trigger pad 0"),
        }
    });
}

fn local_ipv4() -> Option<String> {
    local_ip_address::local_ip().ok().filter(|ip| ip.is_ipv4() && !ip.is_loopback()).map(|ip| ip.to_string())
}

pub fn run() {
    let dir = paths::app_support_dir();
    let log = logging::init(&paths::logs_dir(), 30);
    tracing::info!(data_dir = %dir.display(), "starting");

    let app = tauri::Builder::default()
        // First, so a second launch only focuses this one and exits.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| windows::focus_main(app)))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().with_handler(hotkeys::on_shortcut).build())
        .menu(menu::build)
        .on_menu_event(menu::on_event)
        .invoke_handler(commands::handler())
        .setup(move |app| {
            let outbox = Arc::new(Outbox::default());
            let emitter = Arc::new(TauriEmitter { app: app.handle().clone(), outbox: outbox.clone() });
            let midi: Arc<dyn MidiPorts> = Arc::new(MidirPorts::new());
            let core = boot(&dir, Arc::new(CpalSinkFactory), emitter.clone(), Some(midi))?;
            core.with(|c| {
                c.set_local_ip(local_ipv4());
                c.set_log_path(log.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
                if let Ok(music) = app.path().audio_dir() {
                    c.set_music_dir(music);
                }
            })?;
            app.manage(hotkeys::Hotkeys::default());
            {
                let (app, stop) = (app.handle().clone(), core.stop.clone());
                std::thread::Builder::new().name("padvibe-events".into()).spawn(move || crate::events::pump(app, outbox, stop))?;
            }
            signals::install(core.clone());
            let any = |port| std::net::SocketAddr::from(([0, 0, 0, 0], port));
            crate::api::start(core.clone(), any(9696), any(9697))?;
            autoplay(core.clone());
            // The pump registers global hotkeys from each state it sends: send the first one now.
            emitter.state(&core.with(|c| c.state_snapshot())?);
            app.manage(core);
            app.manage(log);
            // The main window is created only now (`create: false` in tauri.conf.json), so its
            // first `get_state` finds the core managed.
            windows::create_main(app.handle())?;
            Ok(())
        })
        .on_window_event(windows::on_window_event)
        .build(tauri::generate_context!());
    let app = match app {
        Ok(a) => a,
        Err(e) => {
            tracing::error!(error = %e, "cannot start PadVibe");
            eprintln!("PadVibe: cannot start: {e}");
            std::process::exit(1);
        }
    };
    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            if let Some(core) = handle.try_state::<Arc<Core>>() {
                core.shutdown();
            }
        }
    });
}
