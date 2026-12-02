# Pad features addendum (design)

Date: 2026-12-02. Extends `2026-12-01-rust-rewrite-design.md`. Source of the feature list: the user's request "build all of these pad features", from three scouts (competitors, live-show workflows, Jingle Palette / PlayIt Cartwall / RadioBOSS / ProppFrexx). Everything here is per pad unless stated. The old "20 pads per bank" and "no new features" non-goals are superseded for exactly the items below.

## Features and behavior

1. **Play mode** (`playMode`, default `toggle`): what a trigger does when the pad is already playing.
   - `toggle`: pause/resume (the existing behavior).
   - `restart`: restart from the pad's start (trim start) with the pad's fade-in.
   - `stop`: stop (with the pad's fade-out).
   - `ignore`: do nothing while playing.
   - `hold`: plays while the trigger is held (key down / MIDI note-on = play; key up / note-off = stop with fade-out); one-shot semantics otherwise.
   Shift+click or Shift+key always restarts a playing pad regardless of mode (a UI/controller rule, not stored).
2. **Fades**: `fadeInMs` (0–10000, default 0) and `fadeOutMs` (0–10000, default 0). Fade-in ramps the voice gain from 0 on start (in addition to the fixed 10 ms anti-click fade). Fade-out applies to: user stop, `stop` play mode, choke, panic stop, and the end of the pad when `fadeOutMs > 0` (the fade starts `fadeOutMs` before the trim end, so the tail never gets cut). Curve: equal-power (`sqrt`) for fade-in and fade-out. Fades run inside the mixer per sample (no allocation), as a per-voice envelope on top of the smoothed volume.
3. **Panic stop** (global): `Esc` (and a MIDI/HTTP trigger later) fades every voice out over 800 ms and stops; a second press within 2 s hard-stops all voices immediately. The existing `Stop all` button keeps its immediate behavior.
4. **Choke groups** (`chokeGroup`, none or 1–8, default none): starting a pad fades out (using the other pad's `fadeOutMs`, minimum 60 ms) every other playing pad in the same group of the active bank. A pad alone in its group is a "solo" pad only in the sense that nothing else chokes with it; "stop everything" is the `stopAll` pad kind below.
5. **Pad kind** (`kind`, default `sample`): `sample` or `stopAll`. A `stopAll` pad has no file, shows a stop icon, and triggers the panic-style fade-out of all voices (single press) — it is the "stopall" pad of RadioBOSS/PlayIt.
6. **Trim**: `trimStart` (seconds, default 0) and `trimEnd` (seconds, none = end of file). Playback starts at `trimStart`, ends at `trimEnd`; loop pads loop the trimmed region. Position and duration shown in the UI are relative to the trimmed region. "Detect start" analyzes the file and sets `trimStart` to the first sample above −48 dBFS (minus 20 ms), "Detect end" sets `trimEnd` to the last sample above −48 dBFS (plus 120 ms). The pad settings dialog shows the waveform with two draggable markers; values are also numeric fields.
7. **Follow** (`followNext`, default false): when this pad ends naturally (not stopped), the next pad in the bank (by index, skipping empty pads) starts. Chains stop at the last pad or when a pad has `followNext` false; a visited-set guard prevents loops.
8. **Colour** (`color`, already stored): a colour picker in Pad settings and a "Colour" submenu in the right-click menu with the 12 palette hues plus "Default"; custom colours via a hex field; the tile dot, waveform and played overlay use the pad colour. A **paint mode** (toolbar toggle in the bank bar): while on, clicking pads applies the chosen colour instead of playing.
9. **Remaining time on the pad**: a setting `padRemaining` (default on): the pad shows `-m:ss` remaining (instead of the total) while playing; when remaining ≤ 10 s the time turns amber and ≤ 5 s red (same thresholds as the master timer).
10. **Drag and drop**: dropping an audio file on a pad assigns it (exists); dragging a pad tile onto another pad moves it (target empty) or swaps the two pads (target occupied, hold Alt/Option to copy instead); reorders persist (`move_pad(from, to, mode)` with mode `move|swap|copy`, within the active bank; indexes shift for `move` into a non-empty slot = swap). Running voices follow the moved pad's file path (state is by path, so no engine change).
11. **Banks as palettes**: the bottom bar shows the previous and next bank names as small buttons; `Cmd/Ctrl+[` and `Cmd/Ctrl+]` switch to the previous/next bank (switching still stops all audio, as specified).
12. **Global hotkeys** (setting `globalHotkeys`, default off): pad keyboard shortcuts also work while the app is not focused (macOS needs the Accessibility/Input Monitoring permission; the settings row explains this and shows the OS result). Implemented with `tauri-plugin-global-shortcut`; only plain keys and Cmd/Ctrl/Alt combos that are registered successfully are active; conflicts are reported as notices. `hold` mode uses key press/release events where the OS provides them.

## Data model (database v2, not yet released: the v2 migration and fresh schema gain these columns)

`pads`: `play_mode TEXT NOT NULL DEFAULT 'toggle'`, `fade_in_ms INTEGER NOT NULL DEFAULT 0`, `fade_out_ms INTEGER NOT NULL DEFAULT 0`, `choke_group INTEGER NULL`, `kind TEXT NOT NULL DEFAULT 'sample'`, `trim_start REAL NOT NULL DEFAULT 0`, `trim_end REAL NULL`, `follow_next INTEGER NOT NULL DEFAULT 0`. `color` already exists (INTEGER ARGB; NULL = default). Settings: `padRemaining` ('true'/'false', default 'true'), `globalHotkeys` ('true'/'false', default 'false'). The state snapshot (`ui/src/lib/types.ts` contract) gains the matching camelCase fields on `PadView` (`playMode`, `fadeInMs`, `fadeOutMs`, `chokeGroup`, `kind`, `trimStart`, `trimEnd`, `followNext`, `color` already present) and on `SettingsView` (`padRemaining`, `globalHotkeys`).

## Engine

`PlayRequest` gains `fade_in_ms`, `start_seconds` (already), `end_seconds: Option<f64>`, `fade_out_ms` (applied automatically before the end), `loop_region` is the trimmed region. New engine commands: `fade_out_path(path, ms)` (ramp the voices of a path to 0 over `ms` then finish them as `ended: false`), `fade_out_all(ms)`, `analyze_silence(path) -> (first_sound_s, last_sound_s)` (engine thread, off the callback). `VoiceFinished` reports `position_s` in absolute file seconds; the controller subtracts `trimStart` for display.

## Controller

Implements play modes, choke, panic (two-stage), `stopAll` kind, follow, `move_pad`, `set_pad_*` setters (validate ranges), paint mode (UI only), and the new snapshot fields; all through the existing methods and never blocking. New Tauri commands (shell): `set_pad_play_mode{i,mode}`, `set_pad_fades{i,fadeInMs,fadeOutMs}`, `set_pad_choke{i,group}`, `set_pad_kind{i,kind}`, `set_pad_trim{i,start,end}`, `detect_pad_trim{i}`, `set_pad_follow{i,on}`, `set_pad_color{i,color}`, `move_pad{from,to,mode}`, `panic_stop`, `trigger_release{i}` (hold mode key-up), `set_setting` accepts `padRemaining` and `globalHotkeys`.
