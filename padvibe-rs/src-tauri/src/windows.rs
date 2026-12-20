//! Windows: focusing the main window, the timer overlay window and native file drops.
//! The app menu is in `menu.rs`.

use serde::Serialize;
use tauri::{AppHandle, DragDropEvent, Emitter, Manager, Runtime, WebviewUrl, WebviewWindowBuilder, Window, WindowEvent};


pub const TIMER: &str = "timer";
pub const BROADCAST: &str = "broadcast";
pub const DECKS: &str = "decks";

/// The second launch's request: show and focus the running window.
pub fn focus_main<R: Runtime>(app: &AppHandle<R>) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Builds the main window from its `tauri.conf.json` entry.
pub fn create_main<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let config = app.config().app.windows.iter().find(|w| w.label == "main").cloned();
    let config = config.ok_or_else(|| tauri::Error::WindowNotFound)?;
    WebviewWindowBuilder::from_config(app, &config)?.build()?;
    Ok(())
}

/// Opens the always-on-top timer (or brings it forward). Size and position come back from the
/// window-state plugin.
pub fn open_timer<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    if let Some(w) = app.get_webview_window(TIMER) {
        w.show()?;
        return w.set_focus();
    }
    WebviewWindowBuilder::new(app, TIMER, WebviewUrl::App("index.html?window=timer".into()))
        .title("PadVibe Timer")
        .inner_size(260.0, 56.0)
        .min_inner_size(200.0, 56.0)
        .resizable(true)
        .decorations(false)
        .always_on_top(true)
        .build()?;
    Ok(())
}

/// The Broadcast and Deck windows (`index.html?window=<name>`), created on first open and then
/// shown and focused. Size and position come back from the window-state plugin.
pub fn open_window<R: Runtime>(app: &AppHandle<R>, name: &str) -> Result<(), String> {
    let (title, min) = match name {
        BROADCAST => ("PadVibe Broadcast", (900.0, 600.0)),
        DECKS => ("PadVibe Decks", (760.0, 560.0)),
        _ => return Err(format!("Unknown window: {name}")),
    };
    let open = || -> tauri::Result<()> {
        if let Some(w) = app.get_webview_window(name) {
            w.show()?;
            return w.set_focus();
        }
        WebviewWindowBuilder::new(app, name, WebviewUrl::App(format!("index.html?window={name}").into()))
            .title(title)
            .inner_size(1100.0, 760.0)
            .min_inner_size(min.0, min.1)
            .resizable(true)
            .build()?;
        Ok(())
    };
    open().map_err(|e| e.to_string())
}

/// Payload of `file_drop` (`FileDrop` in `types.ts`): x/y in CSS pixels.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct FileDrop {
    pub paths: Vec<String>,
    pub x: f64,
    pub y: f64,
}

pub fn file_drop(paths: &[std::path::PathBuf], physical: (f64, f64), scale: f64) -> FileDrop {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    FileDrop {
        paths: paths.iter().map(|p| p.to_string_lossy().into_owned()).collect(),
        x: physical.0 / scale,
        y: physical.1 / scale,
    }
}

pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    match event {
        // The Deck window takes file drops too (onto a playlist).
        WindowEvent::DragDrop(DragDropEvent::Drop { paths, position }) if matches!(window.label(), "main" | DECKS) => {
            // macOS reports the position already in CSS pixels (wry divides nothing, tauri only
            // labels it physical); Windows and Linux report physical pixels.
            let scale = if cfg!(target_os = "macos") { 1.0 } else { window.scale_factor().unwrap_or(1.0) };
            tracing::info!(files = paths.len(), x = position.x, y = position.y, scale, window = window.label(), "file dropped");
            // Only the window that got the drop: its position means nothing in the other window.
            if let Err(e) = window.emit_to(window.label(), "file_drop", file_drop(paths, (position.x, position.y), scale)) {
                tracing::warn!(error = %e, "file_drop emit failed");
            }
        }
        // Closing the main window quits, even while the timer window is open.
        WindowEvent::Destroyed if window.label() == "main" => window.app_handle().exit(0),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_position_is_in_css_pixels() {
        let d = file_drop(&["/a/b.wav".into()], (300.0, 150.0), 2.0);
        assert_eq!(d, FileDrop { paths: vec!["/a/b.wav".into()], x: 150.0, y: 75.0 });
        assert_eq!(file_drop(&[], (10.0, 20.0), 0.0).x, 10.0);
    }
}
