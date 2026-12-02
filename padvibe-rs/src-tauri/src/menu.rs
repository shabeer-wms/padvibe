//! The native app menu (replaces Tauri's default). Items the UI owns emit the `menu` event to the
//! main window with their id (`UI_IDS`); the timer window, full screen, bank switching and help
//! are handled here.

use std::sync::Arc;

use tauri::menu::{IsMenuItem, Menu, MenuBuilder, MenuEvent, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::app::Core;
use crate::windows;

pub const ADD_PAD: &str = "add_pad";
pub const ADD_BACKGROUND_PAD: &str = "add_background_pad";
pub const IMPORT_AUDIO: &str = "import_audio";
pub const TOGGLE_MIXER: &str = "toggle_mixer";
/// The ids sent to the UI as the `menu` event payload.
pub const UI_IDS: [&str; 4] = [ADD_PAD, ADD_BACKGROUND_PAD, IMPORT_AUDIO, TOGGLE_MIXER];

pub const TIMER: &str = "timer_window";
pub const BROADCAST: &str = "broadcast_window";
pub const DECKS: &str = "decks_window";
pub const FULLSCREEN: &str = "fullscreen";
pub const NEXT_BANK: &str = "next_bank";
pub const PREV_BANK: &str = "prev_bank";
pub const HELP: &str = "help";
pub const HELP_URL: &str = "https://padvibe.pro26.in";

pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let file = SubmenuBuilder::new(app, "File")
        .text(ADD_PAD, "Add Pad")
        .text(ADD_BACKGROUND_PAD, "Add Background Pad")
        .separator()
        .text(IMPORT_AUDIO, "Import Audio…")
        .separator()
        .close_window()
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edit").cut().copy().paste().select_all().build()?;
    let prev = MenuItemBuilder::with_id(PREV_BANK, "Previous Bank").accelerator("CmdOrCtrl+[").build(app)?;
    let next = MenuItemBuilder::with_id(NEXT_BANK, "Next Bank").accelerator("CmdOrCtrl+]").build(app)?;
    let view = SubmenuBuilder::new(app, "View")
        .text(TOGGLE_MIXER, "Show/Hide Mixer")
        .text(TIMER, "Timer Window")
        .text(BROADCAST, "Broadcast")
        .text(DECKS, "Decks")
        .text(FULLSCREEN, "Toggle Full Screen")
        .separator()
        .items(&[&prev, &next])
        .build()?;
    let window = SubmenuBuilder::new(app, "Window").minimize().maximize_with_text("Zoom").build()?;
    let help = SubmenuBuilder::new(app, "Help").text(HELP, "PadVibe Help").build()?;
    #[cfg(target_os = "macos")]
    let app_menu = SubmenuBuilder::new(app, "PadVibe")
        .about(None)
        .separator()
        .services()
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .quit()
        .build()?;
    let mut items: Vec<&dyn IsMenuItem<R>> = Vec::new();
    #[cfg(target_os = "macos")]
    items.push(&app_menu);
    items.extend([&file as &dyn IsMenuItem<R>, &edit, &view, &window, &help]);
    MenuBuilder::new(app).items(&items).build()
}

pub fn on_event<R: Runtime>(app: &AppHandle<R>, e: MenuEvent) {
    let id = e.id().as_ref();
    match id {
        TIMER => {
            if let Err(e) = windows::open_timer(app) {
                tracing::warn!(error = %e, "cannot open the timer window");
            }
        }
        BROADCAST | DECKS => {
            let name = if id == BROADCAST { windows::BROADCAST } else { windows::DECKS };
            if let Err(e) = windows::open_window(app, name) {
                tracing::warn!(error = %e, "cannot open the {name} window");
            }
        }
        FULLSCREEN => {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_fullscreen(!w.is_fullscreen().unwrap_or(false));
            }
        }
        NEXT_BANK | PREV_BANK => {
            if let Some(core) = app.try_state::<Arc<Core>>() {
                let _ = core.with(|c| if id == NEXT_BANK { c.next_bank() } else { c.prev_bank() });
            }
        }
        HELP => open_url(HELP_URL),
        _ if UI_IDS.contains(&id) => {
            if let Err(e) = app.emit_to("main", "menu", id) {
                tracing::warn!(id, error = %e, "menu emit failed");
            }
        }
        _ => {}
    }
}

/// The default browser, without a plugin for one constant URL.
fn open_url(url: &str) {
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let r = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(e) = r {
        tracing::warn!(url, error = %e, "cannot open the browser");
    }
}
