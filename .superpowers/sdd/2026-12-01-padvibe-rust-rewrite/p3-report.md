# P3 report: controller semantics for the pad features

Status: DONE. Branch `feat/rust-rewrite`. The commits are listed at the end of this report.

## What changed

- `controller/playback.rs`
  - **`play_pad` play modes.** These apply while the path is Playing:
    - `toggle` pauses (fades out when `fadeOutMs > 0`); the `VoiceFinished` corrects the stored cursor to where the fade started.
    - `restart` stops the old voice (fade or stop at once), then starts from `trimStart`.
    - `stop` stops with the fade and clears the cursor.
    - `ignore` and `hold` do nothing.

    Starting still ignores triggers. Stopped and Paused pads start, a paused one from its cursor.
  - **New methods:** `release_pad` (hold), `restart_pad_forced` (Shift), `panic_stop` (two stages, 2 s window on the injected clock), `stop_all_fade` (800 ms), and private `start_pad`, `pause`, `stop_track`, `stop_path_fading`, `choke_peers` and `follow`.
  - **`start_voice`.** It clamps the start into `[trimStart, trimEnd)`, chokes the group (the fade commands are sent before the `play`), and sends `end_seconds`, `fade_in_ms` and `fade_out_ms`.
  - **`stop_pad`.** It now uses the pad's fade-out.
  - **Seek and skip.** `seek_pad` maps the fraction onto the trim region. `skip_pad` and `restart_pad` clamp to the region and go back to `trimStart`.
  - **`VoiceFinished`.** A natural end (`ended: true`) of a Playing voice runs follow-next.
- `controller/mod.rs`
  - New `CtlError::StopAllPad` and `CtlError::InvalidTrim`, with readable messages.
  - `Track` gains:
    - `pad`: the active-bank index of the pad that started it, used by follow.
    - `open_end` and `file_duration`: the file length is learned from `VoiceStarted` when a start had no trim end.
  - `Controller` gains `panic_at` and `follow_visited`.
  - `pad_view` reports position and duration relative to the region: `position - trimStart` and `duration - trimStart`, both clamped to at least 0. The master timer is unchanged (`duration - position`).
- `controller/pads.rs`
  - New setters: `set_pad_play_mode`, `set_pad_fades`, `set_pad_choke`, `set_pad_kind`, `set_pad_trim`, `set_pad_follow` and `set_pad_color`.
  - Two-step trim detection: `trim_analysis_target` and `apply_detected_trim`.
  - `move_pad`.
- `controller/banks.rs`: `next_bank` and `prev_bank`. They clamp and do not wrap.
- `controller/settings.rs`: `padRemaining` and `globalHotkeys` accept only `true` or `false`.
- `controller/library.rs`: `assign_file` on a `stopAll` pad returns `CtlError::StopAllPad`.
- `controller/midi.rs`:
  - A note-off on a pad's Note trigger calls `release_pad`.
  - A CC with value 0 on a pad's CC trigger calls `release_pad`.
  - Both are no-ops unless the pad is in `hold` mode, so `note_off_ignored` stays green.
- `model.rs`: `PadMoveMode { Move, Swap, Copy }`, serialized lowercase as `move`, `swap` and `copy`.
- No snapshot fields were added.

## New public API for the shell task (P5)

```rust
// controller (all on Controller)
pub fn release_pad(&mut self, i: usize) -> CtlResult                 // trigger_release{i}
pub fn restart_pad_forced(&mut self, i: usize) -> CtlResult          // Shift+click / Shift+key
pub fn panic_stop(&mut self)                                         // panic_stop (Esc)
pub fn stop_all_fade(&mut self)                                      // (used by stopAll pads)
pub fn set_pad_play_mode(&mut self, i: usize, mode: PlayMode) -> CtlResult
pub fn set_pad_fades(&mut self, i: usize, fade_in_ms: u32, fade_out_ms: u32) -> CtlResult
pub fn set_pad_choke(&mut self, i: usize, group: Option<u8>) -> CtlResult
pub fn set_pad_kind(&mut self, i: usize, kind: PadKind) -> CtlResult
pub fn set_pad_trim(&mut self, i: usize, start: f64, end: Option<f64>) -> CtlResult
pub fn trim_analysis_target(&self, i: usize) -> CtlResult<(String, EngineHandle)>
pub fn apply_detected_trim(&mut self, i: usize, path: &str, first: f64, last: f64) -> CtlResult<(f64, Option<f64>)>
pub fn set_pad_follow(&mut self, i: usize, on: bool) -> CtlResult
pub fn set_pad_color(&mut self, i: usize, color: Option<i64>) -> CtlResult
pub fn move_pad(&mut self, from: usize, to: usize, mode: PadMoveMode) -> CtlResult
pub fn next_bank(&mut self) -> bool
pub fn prev_bank(&mut self) -> bool
// set_setting("padRemaining" | "globalHotkeys", "true" | "false")
// types: padvibe_lib::model::{PlayMode, PadKind, PadMoveMode} (serde: toggle/restart/stop/ignore/hold,
//        sample/stopAll, move/swap/copy)
```

`detect_pad_trim{i}` has to use the two-step contract:

1. Lock, call `trim_analysis_target(i)`, unlock.
2. Call `engine.analyze_silence(&path)`. It blocks for up to 10 s, so the shell runs it in an async command or a blocking task, never under the lock.
3. Lock, call `apply_detected_trim(i, &path, first, last)`, unlock.

Step 3 refuses with `InvalidValue` if the pad's file changed in the meantime. An analysis error string goes straight to the UI.

## Design decisions

- **Choke** keys off the path. Pads that share the starting pad's path are never choked, and that rule also covers "a pad never chokes itself". Starting and Playing peers in the active bank fade out over `max(60, peer.fadeOutMs)` and are marked Stopped right away. Paused peers are left alone. The choke runs inside `start_voice`, so every start chokes: user starts, restarts, follow-next and the device-reroute restart.
- **Restart and forced restart** send the fade or stop for the old voice before the new `play`. The engine applies the fade only to voices that already exist, so the two voices overlap only for the fade.
- **Hold**
  - A release while Starting also stops the start. The late `VoiceStarted` is ignored, as with `stop_pad`.
  - A release on a pad that is not in hold mode is a no-op, so the shell can send key-up for every pad.
- **Panic**
  - The first press runs `stop_all_fade`, which fades over 800 ms and marks every track Stopped with its cursor cleared.
  - A press within 2 s of `panic_at` calls `stop_all` (immediate) and resets the window.
  - `stop_all_fade` from a stopAll pad does not arm the panic window.
- **`set_pad_kind(StopAll)`** stops the pad, drops its file and releases the library copy if nothing else references it, because a stopAll pad has no file. Switching back to `sample` is allowed.
- **Follow-next**
  - It runs only for `VoiceFinished { ended: true }` of the Playing voice. Stops, fades, chokes and panics report `ended: false`.
  - It looks for the next pad after `Track.pad` that has a file and is a sample pad. It does not wrap.
  - The chain ends at a pad that is already playing or that the chain has already visited. `follow_visited` is cleared on every user trigger. Indexes only increase, so the guard can only fire after a `move_pad` during a chain. It is defensive and has no direct test.
- **`move_pad`**
  - `Move` into an empty pad is a swap, and the left-behind empty pad is renamed `Pad <from+1>`. An empty pad has no file, is a sample pad and is still named `Pad <n>`.
  - Shortcuts and MIDI triggers move with the pad.
  - `volume_saves`, `pending_outputs`, `Track.pad` and `follow_visited` are re-keyed with `reindex`, and the bank is saved with `save_group`.
  - `Copy` writes only the target row (`save_pad`), drops the target's pending output choice and releases the target's old file when nothing else references it.
- **`set_pad_trim`**
  - It needs a file.
  - Times are absolute file seconds: `start >= 0`, and the region end (the given end, or the file length once known) must be more than 50 ms after the start.
  - An end past the known file length is rejected.
  - The file length is known only after the pad has played without a trim end. Before that, the engine clamps any end to the file.
  - The new trim applies from the next start, not to a voice that is already playing.
- **`set_pad_color(None)`** stores `DEFAULT_PAD_COLOR`. Storage already loads a NULL colour as the default, so `None` could not round-trip. The task asked for "None = default", and this keeps memory and disk the same.
- **Fades** are clamped to 0..=10000 by `set_pad_fades`.

## Tests: RED, then GREEN

**RED.** The new `tests/controller_pad_features.rs` (36 tests) and the MIDI hold test failed to compile at first, with 99 errors and 2 errors. The errors were: no `PadMoveMode`; no `set_pad_*`, `release_pad`, `restart_pad_forced`, `panic_stop`, `move_pad`, `next_bank`/`prev_bank`, `trim_analysis_target`, `apply_detected_trim`; no `CtlError::InvalidTrim`/`StopAllPad`.

The first GREEN run had 1 failure: `set_pad_color(None)` reloaded as the default colour. That led to the decision above.

**Mutation checks.** The engine has no command-recording hook, so the tests assert observable effects instead: voice counts while fading, and the stored position at the fade start.

- With the fade replaced by an immediate stop, 5 tests fail: the toggle, restart, stop, hold and choke fade tests.
- With the follow call removed, 3 follow tests fail.

**GREEN.** The full `cargo test` run passes 343 tests with 0 failures and no warnings. `controller_pad_features` passed 3 runs in a row. Clippy is not installed for this toolchain, so it was not run.

**Test coverage:**

- Play modes:
  - Toggle with a fade: the position at the fade start, then the resume.
  - Restart, with and without a fade; the overlap lasts only for the fade.
  - Stop, with and without a fade.
  - Ignore while Starting and while Playing.
  - Hold: press, repeat, release with a fade, release while Starting, release when stopped, and release of a non-hold pad.
  - Forced restart from 4 modes and from Paused.
- Trim:
  - The trim region and region-relative display, plus the transport's remaining time.
  - The resume clamp with the absolute engine position.
  - Fade-in starts quiet.
- Panic: both stages, and the 2 s window.
- Choke:
  - Peers fade with their own fade-out or the 60 ms minimum.
  - A peer in another group is not touched.
  - A pad on the same path is not touched.
  - Range validation and persistence.
- stopAll pads: fade everything, refuse a file, and the kind switch clears the file and persists.
- Follow:
  - A chain that skips empty and stopAll pads and stops at a pad without follow.
  - No wrap.
  - No follow on stop, choke or panic.
  - An automatic fade-out end counts as a natural end.
  - Follow uses the moved pad's new index.
- Setters: validation and persistence, trim validation, and the two-step detected trim using the real `analyze_silence`.
- The `padRemaining` and `globalHotkeys` settings.
- `move_pad`:
  - Move into an empty pad (shortcut and MIDI move along, the left-behind pad is renamed).
  - Move into an occupied pad swaps.
  - Swap keeps playing.
  - Copy (no shortcut or MIDI, shared file kept).
  - Errors.
  - Throttled volume saves follow the pad.
- Next and previous bank: the clamp, and audio stops.
- MIDI: note-off and CC 0 release a hold pad.

## Concerns

- **Fade-in on reroute.** The device-reroute restart (`restart_if_playing`) goes through `start_voice`. It therefore also applies the pad's fade-in and chokes. The choke is harmless, but a reroute of a pad with a long fade-in fades in again.
- **Shared paths.** Two pads on one path with different trims or modes share one track. The display subtracts each pad's own `trimStart` from the shared cursor.
- **Trim change during playback.** Changing the trim while a pad plays makes the display region-relative to the new trim until the next start.
- **No frontend contract change.** `PadMoveMode` is a new Rust type only. The UI sends `move`, `swap` or `copy`.
- **MIDI note-on with velocity 0** still counts as a trigger, as it did before. Only a real note-off releases a hold pad.
