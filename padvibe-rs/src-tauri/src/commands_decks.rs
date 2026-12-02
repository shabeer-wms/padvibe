//! Deck and playlist commands (`deck_*`, `playlist_*` in `ui/src/lib/api.ts`). `deck` is the
//! 0-based deck index; thin wrappers like the other controller commands.

use std::sync::Arc;

use tauri::State;

use crate::app::Core;
use crate::controller::{Controller, CtlResult};

type Shared<'a> = State<'a, Arc<Core>>;
type Res<T = ()> = Result<T, String>;

fn ctl<T>(core: &Core, f: impl FnOnce(&mut Controller) -> CtlResult<T>) -> Res<T> {
    core.with(f)?.map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn deck_load(core: Shared<'_>, deck: usize, path: String) -> Res {
    ctl(&core, |c| c.deck_load(deck, &path))
}

#[tauri::command(async)]
pub fn deck_play(core: Shared<'_>, deck: usize) -> Res {
    ctl(&core, |c| c.deck_play(deck))
}

#[tauri::command(async)]
pub fn deck_pause(core: Shared<'_>, deck: usize) -> Res {
    ctl(&core, |c| c.deck_pause(deck))
}

#[tauri::command(async)]
pub fn deck_cue(core: Shared<'_>, deck: usize) -> Res {
    ctl(&core, |c| c.deck_cue(deck))
}

#[tauri::command(async)]
pub fn deck_seek(core: Shared<'_>, deck: usize, seconds: f64) -> Res {
    ctl(&core, |c| c.deck_seek(deck, seconds))
}

#[tauri::command(async)]
pub fn deck_volume(core: Shared<'_>, deck: usize, v: f64) -> Res {
    ctl(&core, |c| c.deck_volume(deck, v))
}

#[tauri::command(async)]
pub fn deck_routing(core: Shared<'_>, deck: usize, to_program: bool, to_cue: bool) -> Res {
    ctl(&core, |c| c.deck_routing(deck, to_program, to_cue))
}

#[tauri::command(async)]
pub fn deck_crossfader(core: Shared<'_>, v: f64) -> Res {
    ctl(&core, |c| c.deck_crossfader(v))
}

#[tauri::command(async)]
pub fn deck_set_playlist(core: Shared<'_>, deck: usize, playlist_id: Option<i64>) -> Res {
    ctl(&core, |c| c.deck_set_playlist(deck, playlist_id))
}

#[tauri::command(async)]
pub fn playlist_create(core: Shared<'_>, name: String) -> Res<i64> {
    ctl(&core, |c| c.playlist_create(&name))
}

#[tauri::command(async)]
pub fn playlist_add(core: Shared<'_>, id: i64, paths: Vec<String>) -> Res {
    ctl(&core, |c| c.playlist_add(id, &paths))
}

#[tauri::command(async)]
pub fn playlist_remove(core: Shared<'_>, id: i64, item_id: i64) -> Res {
    ctl(&core, |c| c.playlist_remove(id, item_id))
}

#[tauri::command(async)]
pub fn playlist_move(core: Shared<'_>, id: i64, from: usize, to: usize) -> Res {
    ctl(&core, |c| c.playlist_move(id, from, to))
}
