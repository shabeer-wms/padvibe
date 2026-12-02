//! One Tauri command per wrapper in `ui/src/lib/api.ts` (authoritative names and arguments;
//! Tauri maps the UI's camelCase keys to these snake_case parameters). Every command runs off
//! the main thread (`async`), holds the controller lock only for the controller call, and
//! returns the controller's readable message as the error.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Runtime, State};

use crate::app::Core;
use crate::controller::{is_supported_audio, Controller, CtlResult};
use crate::events::LearnTargetArg;
use crate::model::{FilterType, PadKind, PadMoveMode, PlayMode};
use crate::snapshot::StateSnapshot;
use crate::storage::library::Library;

type Shared<'a> = State<'a, Arc<Core>>;
type Res<T = ()> = Result<T, String>;

fn ctl<T>(core: &Core, f: impl FnOnce(&mut Controller) -> CtlResult<T>) -> Res<T> {
    core.with(f)?.map_err(|e| e.to_string())
}

/// Runs blocking work (file copies, decoding, engine restarts) on the blocking pool.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

#[tauri::command(async)]
pub fn get_state(core: Shared<'_>) -> Res<StateSnapshot> {
    core.with(|c| c.state_snapshot())
}

// ---- transport and pads ----

#[tauri::command(async)]
pub fn play_pad(core: Shared<'_>, i: usize) -> Res {
    ctl(&core, |c| c.play_pad(i))
}

#[tauri::command(async)]
pub fn stop_pad(core: Shared<'_>, i: usize) -> Res {
    ctl(&core, |c| c.stop_pad(i))
}

#[tauri::command(async)]
pub fn stop_all(core: Shared<'_>) -> Res {
    core.with(|c| c.stop_pads())
}

/// Key-up / note-off: stops a `hold` pad, a no-op for the other modes.
#[tauri::command(async)]
pub fn trigger_release(core: Shared<'_>, i: usize) -> Res {
    ctl(&core, |c| c.release_pad(i))
}

/// Shift+click / Shift+key: restart a playing pad whatever its play mode.
#[tauri::command(async)]
pub fn trigger_pad_restart(core: Shared<'_>, i: usize) -> Res {
    ctl(&core, |c| c.restart_pad_forced(i))
}

/// First press fades everything out; a second within 2 s stops at once.
#[tauri::command(async)]
pub fn panic_stop(core: Shared<'_>) -> Res {
    core.with(|c| c.panic_stop())
}

#[tauri::command(async)]
pub fn seek_pad(core: Shared<'_>, i: usize, fraction: f64) -> Res {
    ctl(&core, |c| c.seek_pad(i, fraction))
}

#[tauri::command(async)]
pub fn skip_pad(core: Shared<'_>, i: usize, seconds: f64) -> Res {
    ctl(&core, |c| c.skip_pad(i, seconds))
}

#[tauri::command(async)]
pub fn restart_pad(core: Shared<'_>, i: usize) -> Res {
    ctl(&core, |c| c.restart_pad(i))
}

/// Copies the file into the library BEFORE taking the controller lock (the controller's
/// `assign_file` contract), then hands the library path over.
#[tauri::command]
pub async fn assign_file(core: Shared<'_>, i: usize, path: String) -> Res {
    let src = PathBuf::from(&path);
    let library = Library::new(core.library.clone());
    let path = blocking(move || {
        Ok(if is_supported_audio(&src) && src.is_file() && !library.is_inside(&src) {
            // A failed copy falls through: the controller uses the file in place or reports it.
            library.import(&src).unwrap_or(src)
        } else {
            src
        })
    })
    .await?;
    ctl(&core, |c| c.assign_file(i, &path))
}

#[tauri::command(async)]
pub fn clear_pad(core: Shared<'_>, i: usize) -> Res {
    ctl(&core, |c| c.clear_pad(i))
}

#[tauri::command(async)]
pub fn rename_pad(core: Shared<'_>, i: usize, name: String) -> Res {
    ctl(&core, |c| c.rename_pad(i, name))
}

#[tauri::command(async)]
pub fn add_pad(core: Shared<'_>, background: bool) -> Res {
    core.with(|c| {
        c.add_pad(background);
    })
}

#[tauri::command(async)]
pub fn remove_pad(core: Shared<'_>, i: usize) -> Res {
    ctl(&core, |c| c.remove_pad(i))
}

// ---- pad settings ----

#[tauri::command(async)]
pub fn set_pad_looping(core: Shared<'_>, i: usize, on: bool) -> Res {
    ctl(&core, |c| c.set_pad_looping(i, on))
}

#[tauri::command(async)]
pub fn set_pad_background(core: Shared<'_>, i: usize, on: bool) -> Res {
    ctl(&core, |c| c.set_pad_background(i, on))
}

#[tauri::command(async)]
pub fn set_pad_shortcut(core: Shared<'_>, i: usize, key: Option<String>) -> Res {
    ctl(&core, |c| c.set_pad_shortcut(i, key))
}

#[tauri::command(async)]
pub fn set_pad_midi(core: Shared<'_>, i: usize, id: Option<i64>) -> Res {
    ctl(&core, |c| c.set_pad_midi(i, id))
}

#[tauri::command(async)]
pub fn set_pad_output(core: Shared<'_>, i: usize, device: Option<String>, channels: Option<Vec<u32>>) -> Res {
    ctl(&core, |c| c.set_pad_output(i, device, channels))
}

#[tauri::command(async)]
pub fn set_pad_filter(core: Shared<'_>, i: usize, filter_type: FilterType, hz: f64) -> Res {
    ctl(&core, |c| c.set_pad_filter(i, filter_type, hz))
}

#[tauri::command(async)]
pub fn assign_pad_fader(core: Shared<'_>, i: usize, fader: Option<String>) -> Res {
    ctl(&core, |c| c.assign_pad_fader(i, fader))
}

#[tauri::command(async)]
pub fn set_pad_play_mode(core: Shared<'_>, i: usize, mode: PlayMode) -> Res {
    ctl(&core, |c| c.set_pad_play_mode(i, mode))
}

#[tauri::command(async)]
pub fn set_pad_fades(core: Shared<'_>, i: usize, fade_in_ms: u32, fade_out_ms: u32) -> Res {
    ctl(&core, |c| c.set_pad_fades(i, fade_in_ms, fade_out_ms))
}

#[tauri::command(async)]
pub fn set_pad_choke(core: Shared<'_>, i: usize, group: Option<u8>) -> Res {
    ctl(&core, |c| c.set_pad_choke(i, group))
}

#[tauri::command(async)]
pub fn set_pad_kind(core: Shared<'_>, i: usize, kind: PadKind) -> Res {
    ctl(&core, |c| c.set_pad_kind(i, kind))
}

#[tauri::command(async)]
pub fn set_pad_trim(core: Shared<'_>, i: usize, start: f64, end: Option<f64>) -> Res {
    ctl(&core, |c| c.set_pad_trim(i, start, end))
}

/// The trim `detect_pad_trim` applied, in absolute file seconds.
#[derive(Serialize, Debug, PartialEq)]
pub struct Trim {
    pub start: f64,
    pub end: Option<f64>,
}

/// The P3 two-step contract: the silence analysis (up to 10 s) runs on the blocking pool with
/// the controller unlocked; the result applies only if the pad still holds the same file.
#[tauri::command]
pub async fn detect_pad_trim(core: Shared<'_>, i: usize) -> Res<Trim> {
    let (path, engine) = ctl(&core, |c| c.trim_analysis_target(i))?;
    let p = path.clone();
    let (first, last) = blocking(move || engine.analyze_silence(&p)).await?;
    let (start, end) = ctl(&core, |c| c.apply_detected_trim(i, &path, first, last))?;
    Ok(Trim { start, end })
}

#[tauri::command(async)]
pub fn set_pad_follow(core: Shared<'_>, i: usize, on: bool) -> Res {
    ctl(&core, |c| c.set_pad_follow(i, on))
}

#[tauri::command(async)]
pub fn set_pad_color(core: Shared<'_>, i: usize, color: Option<i64>) -> Res {
    ctl(&core, |c| c.set_pad_color(i, color))
}

#[tauri::command(async)]
pub fn move_pad(core: Shared<'_>, from: usize, to: usize, mode: PadMoveMode) -> Res {
    ctl(&core, |c| c.move_pad(from, to, mode))
}

// ---- volumes ----

#[tauri::command(async)]
pub fn update_pad_volume(core: Shared<'_>, i: usize, volume: f64) -> Res {
    ctl(&core, |c| c.update_pad_volume(i, volume))
}

#[tauri::command(async)]
pub fn update_fader_volume(core: Shared<'_>, idx: usize, volume: f64) -> Res {
    ctl(&core, |c| c.update_fader_volume(idx, volume))
}

#[tauri::command(async)]
pub fn update_master_volume(core: Shared<'_>, volume: f64) -> Res {
    ctl(&core, |c| c.update_master_volume(volume))
}

// ---- faders ----

#[tauri::command(async)]
pub fn add_fader(core: Shared<'_>, name: String) -> Res<String> {
    ctl(&core, |c| c.add_fader(name))
}

#[tauri::command(async)]
pub fn rename_fader(core: Shared<'_>, id: String, name: String) -> Res {
    ctl(&core, |c| c.rename_fader(&id, name))
}

#[tauri::command(async)]
pub fn delete_fader(core: Shared<'_>, id: String) -> Res {
    ctl(&core, |c| c.delete_fader(&id))
}

#[tauri::command(async)]
pub fn set_fader_midi(core: Shared<'_>, id: String, cc: Option<i64>) -> Res {
    ctl(&core, |c| c.set_fader_midi(&id, cc))
}

// ---- banks ----

#[tauri::command(async)]
pub fn switch_tab(core: Shared<'_>, i: usize) -> Res {
    ctl(&core, |c| c.switch_tab(i))
}

#[tauri::command(async)]
pub fn add_bank(core: Shared<'_>, name: String) -> Res {
    ctl(&core, |c| c.add_bank(name))
}

#[tauri::command(async)]
pub fn rename_bank(core: Shared<'_>, i: usize, name: String) -> Res {
    ctl(&core, |c| c.rename_bank(i, name))
}

#[tauri::command(async)]
pub fn delete_bank(core: Shared<'_>, i: usize) -> Res {
    ctl(&core, |c| c.delete_bank(i))
}

/// False when already on the last bank (no wrap).
#[tauri::command(async)]
pub fn next_bank(core: Shared<'_>) -> Res<bool> {
    core.with(|c| c.next_bank())
}

/// False when already on the first bank (no wrap).
#[tauri::command(async)]
pub fn prev_bank(core: Shared<'_>) -> Res<bool> {
    core.with(|c| c.prev_bank())
}

// ---- devices and MIDI ----

#[tauri::command(async)]
pub fn select_audio_device(core: Shared<'_>, name: Option<String>) -> Res {
    core.with(|c| c.select_global_device(name))
}

#[tauri::command(async)]
pub fn refresh_audio_devices(core: Shared<'_>) -> Res {
    crate::audio::cpal_sink::want_asio(); // the user asked for the full list
    core.with(|c| c.refresh_audio_devices())
}

#[tauri::command(async)]
pub fn refresh_midi_devices(core: Shared<'_>) -> Res {
    core.with(|c| c.midi_refresh())
}

#[tauri::command(async)]
pub fn midi_connect(core: Shared<'_>, name: String) -> Res {
    core.with(|c| c.midi_connect(name))
}

#[tauri::command(async)]
pub fn midi_disconnect(core: Shared<'_>) -> Res {
    core.with(|c| c.midi_disconnect())
}

#[tauri::command(async)]
pub fn start_learn(core: Shared<'_>, target: LearnTargetArg) -> Res {
    let target = target.to_target()?;
    ctl(&core, |c| c.start_learn(target))
}

#[tauri::command(async)]
pub fn cancel_learn(core: Shared<'_>) -> Res {
    core.with(|c| c.cancel_learn())
}

// ---- app ----

#[tauri::command]
pub async fn set_setting(core: Shared<'_>, key: String, value: String) -> Res {
    let core = core.inner().clone();
    blocking(move || {
        core.with(|c| c.set_setting(&key, &value)).map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
        // Device names are per host: reopen the device list on the new one at once.
        if key == "audioHost" {
            core.restart_engine()?;
        }
        Ok(())
    })
    .await
}

/// 100 peaks normalized to 0..1, or the readable error.
pub fn waveform_peaks(path: &Path) -> Res<Vec<f32>> {
    crate::audio::waveform::waveform(path, 100).map(|(peaks, _)| peaks).map_err(|e| {
        tracing::debug!(path = %path.display(), error = %e, "waveform failed");
        format!("Could not read {}", path.display())
    })
}

/// Decodes on the blocking pool, never under the controller lock or on the main thread.
#[tauri::command]
pub async fn get_waveform(path: String) -> Res<Vec<f32>> {
    blocking(move || waveform_peaks(Path::new(&path))).await
}

#[tauri::command]
pub async fn open_timer_window<R: Runtime>(app: AppHandle<R>) -> Res {
    crate::windows::open_timer(&app).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn restart_engine(core: Shared<'_>) -> Res {
    let core = Arc::clone(&core);
    blocking(move || core.restart_engine()).await
}

pub fn handler<R: Runtime>() -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        get_state,
        play_pad,
        stop_pad,
        stop_all,
        trigger_release,
        trigger_pad_restart,
        panic_stop,
        seek_pad,
        skip_pad,
        restart_pad,
        assign_file,
        clear_pad,
        rename_pad,
        add_pad,
        remove_pad,
        set_pad_looping,
        set_pad_background,
        set_pad_shortcut,
        set_pad_midi,
        set_pad_output,
        set_pad_filter,
        assign_pad_fader,
        set_pad_play_mode,
        set_pad_fades,
        set_pad_choke,
        set_pad_kind,
        set_pad_trim,
        detect_pad_trim,
        set_pad_follow,
        set_pad_color,
        move_pad,
        update_pad_volume,
        update_fader_volume,
        update_master_volume,
        add_fader,
        rename_fader,
        delete_fader,
        set_fader_midi,
        switch_tab,
        add_bank,
        rename_bank,
        delete_bank,
        next_bank,
        prev_bank,
        select_audio_device,
        refresh_audio_devices,
        refresh_midi_devices,
        midi_connect,
        midi_disconnect,
        start_learn,
        cancel_learn,
        set_setting,
        get_waveform,
        open_timer_window,
        restart_engine,
        crate::commands_decks::deck_load,
        crate::commands_decks::deck_play,
        crate::commands_decks::deck_pause,
        crate::commands_decks::deck_cue,
        crate::commands_decks::deck_seek,
        crate::commands_decks::deck_volume,
        crate::commands_decks::deck_routing,
        crate::commands_decks::deck_crossfader,
        crate::commands_decks::deck_set_playlist,
        crate::commands_decks::playlist_create,
        crate::commands_decks::playlist_add,
        crate::commands_decks::playlist_remove,
        crate::commands_decks::playlist_move,
        crate::commands_broadcast::list_input_devices,
        crate::commands_broadcast::set_input,
        crate::commands_broadcast::remove_input,
        crate::commands_broadcast::set_input_volume,
        crate::commands_broadcast::set_program_volume,
        crate::commands_broadcast::set_pad_program,
        crate::commands_broadcast::stream_profile_save,
        crate::commands_broadcast::stream_profile_delete,
        crate::commands_broadcast::stream_profile_test,
        crate::commands_broadcast::stream_go_live,
        crate::commands_broadcast::stream_stop,
        crate::commands_broadcast::record_start,
        crate::commands_broadcast::record_stop,
        crate::commands_broadcast::stream_set_title,
        crate::commands_broadcast::broadcast_log_clear,
        crate::commands_broadcast::open_window,
    ]
}
