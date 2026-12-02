//! Broadcast, live input, Program and window commands (`ui/src/lib/api.ts` names and
//! arguments); thin wrappers like the other controller commands.

use std::sync::Arc;

use tauri::{AppHandle, Runtime, State};

use crate::app::Core;
use crate::controller::{Controller, CtlResult, InputArg, InputDeviceView};
use crate::storage::broadcast::StreamProfile;

type Shared<'a> = State<'a, Arc<Core>>;
type Res<T = ()> = Result<T, String>;

fn ctl<T>(core: &Core, f: impl FnOnce(&mut Controller) -> CtlResult<T>) -> Res<T> {
    core.with(f)?.map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn list_input_devices(core: Shared<'_>) -> Res<Vec<InputDeviceView>> {
    core.with(|c| c.list_input_devices())
}

#[tauri::command(async)]
pub fn set_input(core: Shared<'_>, input: InputArg) -> Res<i64> {
    ctl(&core, |c| c.set_input(input))
}

#[tauri::command(async)]
pub fn remove_input(core: Shared<'_>, id: i64) -> Res {
    ctl(&core, |c| c.remove_input(id))
}

#[tauri::command(async)]
pub fn set_input_volume(core: Shared<'_>, id: i64, v: f64) -> Res {
    ctl(&core, |c| c.set_input_volume(id, v))
}

#[tauri::command(async)]
pub fn set_program_volume(core: Shared<'_>, v: f64) -> Res {
    ctl(&core, |c| c.set_program_volume(v))
}

#[tauri::command(async)]
pub fn set_pad_program(core: Shared<'_>, i: usize, on: bool, volume: f64) -> Res {
    ctl(&core, |c| c.set_pad_program(i, on, volume))
}

/// `password` null keeps the stored one. The keychain call runs under the lock (it is local).
#[tauri::command(async)]
pub fn stream_profile_save(core: Shared<'_>, profile: StreamProfile, password: Option<String>) -> Res<i64> {
    ctl(&core, |c| c.stream_profile_save(profile, password))
}

#[tauri::command(async)]
pub fn stream_profile_delete(core: Shared<'_>, id: i64) -> Res {
    ctl(&core, |c| c.stream_profile_delete(id))
}

/// Validates, then connects and logs in without sending audio. The network part runs with the
/// controller unlocked; the error is the reason, shown verbatim. The result goes to the log.
#[tauri::command]
pub async fn stream_profile_test(core: Shared<'_>, profile: StreamProfile, password: Option<String>) -> Res<String> {
    let (cfg, password) = ctl(&core, |c| c.stream_profile_target(&profile, password))?;
    let r = crate::stream::probe(&cfg, &password).await;
    core.with(|c| c.stream_profile_tested(&profile.name, &r))?;
    r
}

#[tauri::command(async)]
pub fn stream_go_live(core: Shared<'_>, id: i64) -> Res {
    ctl(&core, |c| c.stream_go_live(id))
}

#[tauri::command(async)]
pub fn stream_stop(core: Shared<'_>) -> Res {
    core.with(|c| c.stream_stop())
}

/// Records the Program mix to a file, live or not.
#[tauri::command(async)]
pub fn record_start(core: Shared<'_>) -> Res {
    ctl(&core, |c| c.record_start())
}

#[tauri::command(async)]
pub fn record_stop(core: Shared<'_>) -> Res {
    core.with(|c| c.record_stop())
}

#[tauri::command(async)]
pub fn stream_set_title(core: Shared<'_>, text: String) -> Res {
    core.with(|c| c.stream_set_title(&text))
}

/// Empties the broadcast log (the UI copies it client side).
#[tauri::command(async)]
pub fn broadcast_log_clear(core: Shared<'_>) -> Res {
    core.with(|c| c.broadcast_log_clear())
}

/// `broadcast` or `decks`: created if missing, otherwise shown and focused.
#[tauri::command]
pub async fn open_window<R: Runtime>(app: AppHandle<R>, name: String) -> Res {
    crate::windows::open_window(&app, &name)
}
