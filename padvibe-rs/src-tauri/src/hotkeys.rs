//! Pad shortcuts as OS-wide hotkeys (setting `globalHotkeys`). The event pump calls `sync` with
//! every state it sends, so turning the setting on or off, switching banks and changing a
//! shortcut all re-register. Press plays the pad, release calls `release_pad` (hold mode).
//!
//! macOS runs every register/unregister on the main thread and the plugin blocks until it is
//! done, and the press handler runs on the main thread too: no lock here is held across a
//! plugin call, or the two would deadlock.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::{Arc, Mutex, MutexGuard};

use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Modifiers, Shortcut, ShortcutEvent, ShortcutState};

use crate::app::Core;
use crate::events::emit_to_all;
use crate::snapshot::StateSnapshot;

#[derive(Default)]
pub struct Hotkeys {
    /// The shortcut labels last synced (empty when off), so an unchanged state costs a compare.
    labels: Mutex<Vec<Option<String>>>,
    /// Registered shortcut id -> (shortcut, pad index in the active bank).
    pads: Mutex<HashMap<u32, (Shortcut, usize)>>,
    /// Shortcuts down now: key repeat must not toggle the pad again.
    held: Mutex<HashSet<u32>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A pad label as a global hotkey: plain keys and Cmd/Ctrl/Alt combos. Shift is refused (in the
/// app Shift+key stops the pad, and a global Shift combo would take that away).
pub fn parse(label: &str) -> Option<Shortcut> {
    Shortcut::from_str(label).ok().filter(|s| !s.mods.contains(Modifiers::SHIFT))
}

/// The labels to register for `s`: the active bank's shortcuts by pad index, or none when off.
pub fn wanted(s: &StateSnapshot) -> Vec<Option<String>> {
    if !s.settings.global_hotkeys {
        return Vec::new();
    }
    s.banks.get(s.active_bank).map(|b| b.pads.iter().map(|p| p.keyboard_shortcut.clone()).collect()).unwrap_or_default()
}

/// Re-registers when `wanted(s)` changed; failures (in use elsewhere, not a hotkey key) are notices.
pub fn sync<R: Runtime>(app: &AppHandle<R>, s: &StateSnapshot) {
    let Some(hk) = app.try_state::<Hotkeys>() else { return };
    let labels = wanted(s);
    {
        let mut last = lock(&hk.labels);
        if *last == labels {
            return;
        }
        *last = labels.clone();
    }
    let gs = app.global_shortcut();
    let old = std::mem::take(&mut *lock(&hk.pads));
    lock(&hk.held).clear();
    for (sc, _) in old.into_values() {
        let _ = gs.unregister(sc);
    }
    let mut pads = HashMap::new();
    for (i, label) in labels.iter().enumerate() {
        let Some(label) = label else { continue };
        let Some(sc) = parse(label) else {
            emit_to_all(app, "notice", format!("{label} cannot be a global hotkey"));
            continue;
        };
        match gs.register(sc) {
            Ok(()) => {
                pads.insert(sc.id(), (sc, i));
            }
            Err(e) => {
                tracing::warn!(label, error = %e, "global hotkey not registered");
                emit_to_all(app, "notice", format!("Global hotkey {label} is not available: it is in use by another app"));
            }
        }
    }
    tracing::info!(count = pads.len(), "global hotkeys registered");
    *lock(&hk.pads) = pads;
}

/// The plugin's handler for every registered shortcut.
pub fn on_shortcut<R: Runtime>(app: &AppHandle<R>, sc: &Shortcut, e: ShortcutEvent) {
    let (Some(hk), Some(core)) = (app.try_state::<Hotkeys>(), app.try_state::<Arc<Core>>()) else { return };
    let Some(&(_, i)) = lock(&hk.pads).get(&sc.id()) else { return };
    let r = match e.state {
        ShortcutState::Pressed if lock(&hk.held).insert(sc.id()) => core.with(|c| c.play_pad(i)),
        ShortcutState::Pressed => return,
        ShortcutState::Released => {
            lock(&hk.held).remove(&sc.id());
            core.with(|c| c.release_pad(i))
        }
    };
    if let Ok(Err(e)) = r {
        tracing::debug!(pad = i, error = %e, "global hotkey");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri_plugin_global_shortcut::Code;

    #[test]
    fn plain_keys_and_cmd_ctrl_alt_combos_only() {
        assert_eq!(parse("Q").map(|s| (s.mods, s.key)), Some((Modifiers::empty(), Code::KeyQ)));
        assert_eq!(parse("7").map(|s| s.key), Some(Code::Digit7));
        assert_eq!(parse("Ctrl+Alt+F1").map(|s| (s.mods, s.key)), Some((Modifiers::CONTROL | Modifiers::ALT, Code::F1)));
        assert_eq!(parse("Cmd+K").map(|s| s.mods), Some(Modifiers::SUPER));
        assert!(parse("Shift+Q").is_none());
        assert!(parse("Ж").is_none());
        assert!(parse("").is_none());
    }
}
