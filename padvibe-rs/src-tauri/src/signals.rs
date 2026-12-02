//! SIGTERM, SIGINT and SIGHUP (macOS and Linux): log, save, close the audio streams, exit 0.

use std::sync::Arc;

use crate::app::Core;

#[cfg(unix)]
pub fn install(core: Arc<Core>) {
    use tokio::signal::unix::{signal, SignalKind};
    tauri::async_runtime::spawn(async move {
        let (Ok(mut term), Ok(mut int), Ok(mut hup)) =
            (signal(SignalKind::terminate()), signal(SignalKind::interrupt()), signal(SignalKind::hangup()))
        else {
            tracing::warn!("cannot install signal handlers");
            return;
        };
        let name = tokio::select! {
            _ = term.recv() => "SIGTERM",
            _ = int.recv() => "SIGINT",
            _ = hup.recv() => "SIGHUP",
        };
        tracing::info!(signal = name, "signal received; shutting down");
        let _ = tauri::async_runtime::spawn_blocking(move || core.shutdown()).await;
        std::process::exit(0);
    });
}

#[cfg(not(unix))]
pub fn install(_core: Arc<Core>) {}
