# PadVibe native Rust rewrite — design

Date: 2026-12-01. Status: draft for approval. Shell: Tauri 2 (Rust core, Svelte web UI).

## Intent and why

PadVibe is a pad-based audio sample trigger for live use (streaming, podcasting, performance). Today it is two processes: a Flutter UI and a Python sidecar that owns audio and MIDI, joined by a WebSocket. The owner says it "is not running perfectly". The evidence in the repo points at the audio engine and the process split: the last five fixes were engine freezes, a wedged PortAudio stream, stacked duplicate streams and device races, and the Python sidecar needs PyInstaller plus arm64/x86_64 build workarounds and costs seconds at launch.

The owner chose a full rewrite as one native Rust application for macOS (Apple Silicon and Intel), Windows and Linux. A Python UI was considered and rejected: the audio engine is already Python, and Python's GIL and garbage collector are the wrong base for real-time audio.

Success means: one executable, no sidecar and no WebSocket bridge; pads fire with low, steady latency; the engine cannot wedge the UI; existing users keep their pads, groups, faders, settings and audio library when they upgrade; every behavior listed under "Behavior to preserve" still works.

## Goals

- Single native binary per platform; starts in well under a second with no unpack step.
- A real-time-safe audio path: no locks, allocation or blocking calls in the audio callback.
- Feature parity with PadVibe 1.10.2 (inventory below), including the local HTTP API, the timer WebSocket and OBS overlay page, MIDI learn, mixer faders and keyboard shortcuts.
- In-place upgrade: same database file and audio library location as the current app.
- Installers for the same targets CI ships today: macOS arm64 and x86_64, Windows x64, Linux x64.

## Non-goals

- No new product features beyond the items listed under "Calls I made" and "Decisions made by the owner" (filters, always-on-top timer, MIDI auto-reconnect, pre-decode). Anything not listed there is out.
- No web, Android or iOS targets. The `web`, `android`, `ios` folders in the current repo are scaffolding only.
- No plugin hosting (VST/AU), no MIDI output, no undo, no project import/export.
- No change to the HTTP API contract except bounds-checking (below).

## Anti-goals

- A rewrite that looks or feels worse than the current app on a daily-use path (pad grid, meters, timer).
- Reintroducing any helper process, or any step that re-extracts files at launch.
- Losing a user's existing data on upgrade.

## Constraints

- Tauri 2 is the application shell (owner's choice): a Rust core plus a web UI in the system webview. The UI must render Malayalam, Hindi and Arabic (including right-to-left) pad, tab and file names correctly; this is why egui, which cannot shape those scripts, was dropped. The system webview is WebView2 on Windows, WKWebView on macOS and WebKitGTK on Linux, so the UI is tested on all three and meters and waveforms must stay smooth on WebKitGTK.
- Must run on x86_64 and aarch64 macOS (minimum macOS 10.15 as today), Windows 10+ x64, Linux x64 (ALSA/PulseAudio/PipeWire via cpal's ALSA backend).
- Stored `Pad.midiNote` and `Fader.midiCc` values are "Trigger IDs" and must keep their exact encoding so old databases keep working (see MIDI).
- macOS bundle id stays `com.pro26.pads`; the app is distributed outside the App Store, unsandboxed, with a Homebrew cask.

## Approaches considered

UI toolkit (decided with the owner):

| Option | Trade-off | Outcome |
|---|---|---|
| egui | Pure Rust, least code; cannot shape Malayalam, Hindi or Arabic | Chosen first, then **rejected** when the owner needed those scripts |
| Slint | Polished declarative UI; unverified complex-script shaping, weaker window control, GPL or royalty-free desktop license | Rejected (unverified) |
| iced | Pure Rust, cosmic-text shaping probably adequate but unverified, multi-window less proven | Rejected (unverified) |
| Tauri 2 (web UI) | System text layout shapes all scripts and RTL correctly; first-class multi-window, always-on-top, drag-drop, single-instance; web UI can reuse the `padvibe-web` design; Linux WebKitGTK can stutter at 60 fps and meter data crosses an IPC bridge | **Chosen** |

Audio architecture (my call, see Calls I made): per-device mixer stream versus the current one-stream-per-play model. A mixer with one output stream per device is chosen because per-play streams caused the wedges and races, and because it gives a true master bus for the limiter and meters.

## Architecture

A Tauri 2 project at `padvibe-rs/` in the repo root: a Rust core crate (`src-tauri/`) and a web frontend (`ui/`, Svelte + TypeScript, built with Vite). The old Flutter and sidecar code stay in place until the new app replaces them; deleting them is a separate decision.

The Rust core is the single source of truth. The frontend is a thin view: it calls Tauri commands (`invoke`) for every action (play, stop, assign file, change volume, and so on) and renders state pushed from Rust as events. It holds no business logic beyond layout, the meter ballistics and the timer-urgency blink.

Threads:

1. **Webview and Tauri main thread**: the UI renders in the webview; the Rust main thread handles windows, menus, dialogs and file-drop. No audio or database work runs here.
2. **Audio callback threads** (one per open output device, owned by cpal): pull commands from a lock-free SPSC queue, mix active voices into the output buffer, apply the master soft limiter, write levels and voice cursors to atomics. No allocation, locking, logging or I/O inside the callback.
3. **Engine thread**: owns device management, voice lifecycle, the decode cache and disk streaming. It turns controller commands into audio-thread commands, runs device-recovery logic, and publishes events.
4. **Tokio runtime** (small, 2 worker threads): HTTP API on port 9696, timer WebSocket on port 9697, webhook poster.
5. **MIDI**: midir input callbacks forward parsed messages into the controller over a channel.

State: a single `Controller` (app logic, currently `HomeController`) holds pads, groups, faders, settings and a handle to the engine. All inputs (frontend commands, keyboard events forwarded by the frontend, MIDI, HTTP) call the same controller methods, as the Flutter app does today. The controller is shared with the API through an `Arc<Mutex<_>>` held only for short, non-blocking operations; it never holds the lock across an engine call that can block.

Frontend traffic: the controller emits a full-state snapshot event (`state`) after every change and a small `transport` event (pad states, positions, remaining timer) at 20 Hz while anything plays. A `levels` event carries master peak and RMS at 30 Hz. The frontend runs the meter ballistics in `requestAnimationFrame` from the latest `levels` value. Events are coalesced, so a slow webview drops frames instead of backing up the engine.

Crates (my picks): `tauri` 2 with plugins `dialog`, `single-instance`, `window-state` and `log`-free custom logging, `cpal`, `symphonia` (mp3, wav, ogg, flac), `rubato` (resampling), `rtrb` (lock-free queue), `midir`, `rusqlite` (bundled SQLite), `axum` + `tokio`, `tokio-tungstenite` (timer socket), `reqwest` with rustls (webhook), `tracing` + `tracing-appender`, `serde`/`serde_json`, `directories`, `local-ip-address`. Frontend: Svelte, TypeScript, Vite.

## Audio engine

### Decode and cache

- Formats: mp3, wav, ogg, flac (what the file picker offers today).
- Files decode fully to interleaved f32 and live in an LRU cache with a 600 MB total budget. A file whose decoded size exceeds 100 MB streams from disk through a decoder thread and a ring buffer instead of being cached. Cache entries invalidate on mtime or size change. The cache always keeps at least one entry. Unloading a path stops its voices and evicts it.
- Decoded buffers are immutable and shared (`Arc<[f32]>`). Gain, fades and routing write into the output block only, never into the cached data (a past bug).
- Waveform requests: 100 points, each the max absolute sample across channels within a block of `max(1, frames/100)`, normalized 0..1; the UI caches results per path and uses the same retry backoff idea (1, 2, 4... seconds, 30 s after five failures). Decoding for a waveform runs on the engine thread, never the UI thread.

### Mixer

- One output stream per output device in use, at the device's native rate and channel count. Per-pad device selection opens a second stream; two pads can play on two devices at once as today.
- Source files are resampled to the device rate when they differ (rubato, done off the audio thread when a voice is created for cached files, and in the decoder thread for streamed files).
- A voice has: shared buffer or stream handle, cursor (frame index, atomic, readable by the engine), volume, loop flag, output channel list, a 10 ms linear fade-in, and a `finished` flag.
- Per block, per voice: `sample = data * voice_volume * master_volume`, fade-in on the first 10 ms, then routing. Routing with no channel list: mono is duplicated to channels 0 and 1; if input and output channel counts are equal, copy straight; otherwise copy `min(in, out)` channels. With an explicit list `[c0, c1, ...]`: `out[:, target_i] += in[:, i % in_channels]`, ignoring targets beyond the device's channel count. Voices sum into the device bus.
- **Master soft limiter** on the summed bus: `tanh`, applied to the bus, not per voice. This changes loudness when many pads overlap compared with 1.10.2 (which limited each stream and let the OS sum them); see Calls I made.
- A voice never ends itself inside the callback beyond setting `finished` and writing silence. Voice removal and any stream teardown happen on the engine thread (the core lesson of the PortAudio wedge fixes). An empty looping file must not spin: a loop that wraps twice without producing a sample ends the voice.
- Loop toggle and seek apply live to a running voice through the command queue; seek clamps to `[0, frames]` and clears `finished`.

### Play, pause, stop semantics (preserve exactly)

- Pad state is keyed by file path, not pad index: two pads with the same path share play, stop and position.
- Triggering a pad with no path does nothing. A path missing on disk is cleared and saved.
- Triggering a pad whose path is playing **pauses** it: voices stop and the cursor is stored; the next trigger starts a new voice at the stored position.
- Stop (Shift+key, `/stop/<i>`) stops all voices for that path and clears the stored position. Stop all (Space, button, `/stop_all`) clears everything.
- Switching tabs stops all audio, and plays are ignored for 100 ms during the switch.
- A pad is `starting` from trigger until the engine confirms the voice; repeat triggers on a `starting` pad are ignored, with a 2 s expiry if the confirmation never arrives. This is the fix for stacked duplicate streams.
- Playback position and duration come from the voice cursor, not wall-clock time. The master timer and API positions use them, which removes the drift in 1.10.2.

### Devices and recovery

- Device list: output devices only, `{id, name, hostapi, channels}`. Duplicates across host APIs are filtered to one host API per platform (CoreAudio, WASAPI, ALSA/Pulse).
- **Device ids.** cpal has no stable integer ids, and the old integer ids were PortAudio indices, which depend on enumeration order and cannot be mapped to cpal devices. New ids are the index into the app's own list, sorted by name and re-numbered on each enumeration (the same instability as before, so API clients keep the same `/audio/devices/<id>/select` shape). Identity is by name: the v2 migration adds `pads.device_name TEXT`, new saves write it, and everything resolves by name first. Old rows that have only a `device_id` cannot be resolved, so on first launch they are reset to follow the global device (`device_id` null, `output_channels` cleared) and a one-time notice says per-pad device routing needs to be set again. The global device is unaffected because `selectedAudioDeviceName` is already stored.
- **Latency and first trigger.** Default buffer is 256 frames (about 5 ms at 48 kHz), target trigger-to-sound under 20 ms for a cached file, with the buffer size exposed in Settings → Audio. To avoid a late first hit, the pads of the current tab are decoded in the background on load and on tab switch, within the cache budget; a pad pressed before its file is decoded stays `starting` until the voice is ready, then plays from the start.
- Selection is remembered by name and id; at startup the app re-resolves by name first, then id, retrying up to 10 times at 500 ms intervals as today. A device that is gone falls back to the system default with 2 channels.
- Opening a device stream retries once after 200 ms on failure. If that fails and nothing else is playing, the engine rebuilds its host and re-resolves the device by name before falling back to the default device.
- A global device change is debounced 400 ms and restarts the pads that follow the default device. Unlike 1.10.2, the restart carries the pad's volume, loop flag, routing and background flag, and resumes from the voice cursor.
- A per-pad device change is debounced 300 ms and resets that pad's channel selection, then restarts it if playing, with the same carry-over.
- If an audio operation on the engine thread exceeds its deadline (open or close stuck for more than 5 s), the engine thread is abandoned and rebuilt, voices are reported stopped to the UI, and the UI stays responsive. This replaces the process-restart watchdog.

### Filters

LPF and HPF were stored and advertised but never applied in 1.10.2, and the UI was removed. Decision: implement them as a per-voice biquad (12 dB/oct, `lowpass`/`highpass`, cutoff 20 Hz to 20 kHz, default `none` at 20000 Hz) and restore a control in the pad settings Output tab. Existing rows with `filter_type = 'none'` behave as before. If the owner would rather not ship filters, this section is deleted and the columns stay unused.

### Metering

- The audio thread computes, per block on the master bus, L and R peak and RMS from hardware channels 0 and 1 and publishes them as atomics. This is a true bus measurement, not the summed-RMS approximation of 1.10.2.
- The frontend applies the existing ballistics each animation frame (~60 fps) using the peak from the latest `levels` event: instant rise; decay `* 0.85` per 16 ms tick; values under 0.001 clamp to 0; peak-hold follows the displayed value and after 60 ticks without a new high decays `* 0.95` per tick; hold marker is a 2 px line shown when peak > 0.01. The meter is a slim vertical bar with the gradient `#2FBF71` to `#F2B93B` to `#E5484D` at stops 62%, 82%, 100% (see Theme).
- `/levels` and the `/state` field `master_volume_levels` keep reporting RMS values `rms_l/rms_r` and `left/right` from the latest block (names unchanged for compatibility).

### Faders, taper and smoothing

Every volume control (pad volume, mixer faders, the Master fader, the pad right-click quick volume, the HTTP `/volume/...` endpoints and MIDI CC faders) is a **fader position** `p` in `[0, 1]`, and the audio gain is the audio-taper of that position, not a linear amplitude: `gain(p) = p^3`, so `dB(p) = 60 * log10(p)`, unity (0 dB) is the top of the travel (`p = 1`), `p = 0.9` is about -2.7 dB, `0.75` about -7.5 dB, `0.5` -18 dB, `0.25` -36 dB, `0.1` -60 dB, and `p = 0` is exact silence. The inverse is `p = cbrt(gain)`. The taper lives in one pure module (`src/audio/taper.rs`: `position_to_gain`, `gain_to_position`, `position_to_db`) used by the controller; the engine and the mixer work in gain.

Gain changes never step. The mixer smooths each voice's gain and the master gain per sample with a one-pole smoother (time constant 10 ms, snapping to the target when within 1e-5), so dragging a fader, a 7-bit MIDI CC staircase (0..127) or an HTTP volume jump produces no zipper noise and no clicks. A new voice starts at its target gain (no ramp from silence; the existing 10 ms fade-in still applies). The smoothing runs inside the audio callback without allocation.

A fader that is mapped to a MIDI CC stays a real fader: the mouse (and the HTTP API) can still move it at any time, and the on-screen fader follows MIDI moves smoothly. The last writer wins; there is no lock-out and no pickup mode (the value jumps to the hardware position when the hardware moves). A mapped CC value maps to `p = value / 127`. Continuous changes (MIDI streams of ~100 messages per second, mouse drags) mark the state dirty and the controller emits at most 30 `state` events per second; the UI animates the thumb and fill between snapshots (a short ease of about 80 ms, disabled while the user is dragging that fader). Fader and pad sliders in the UI show the position as a percentage with the dB value in the tooltip and as a small readout while dragging; double-click resets to unity (`p = 1`); arrow keys move by 1 %, Shift+arrows by 5 %.

Stored values are positions (the `volume` columns, the API field `volume`, the state `volume`). On upgrade the v2 migration converts the existing v1 linear-amplitude values with `p = cbrt(gain)` for `pads.volume` and `faders.volume`, so every pad and fader keeps exactly the loudness it had (the pre-migration backup keeps the originals; a downgrade to the Flutter app would read positions as gains and play louder).

## MIDI

- Input only, via midir. Forwarded message types: note on/off, control change, program change, poly aftertouch, channel aftertouch, pitch bend. Only note on, control change and program change drive behavior, as today.
- **Trigger ID encoding is unchanged:** note `10000 + ch*200 + note`; control change `30000 + ch*200 + cc`; program change `50000 + ch*200 + program`; channel 0-based. Display names are `Note n (Ch c+1)`, `CC n (Ch c+1)`, `PC n (Ch c+1)`, and values below 10000 display as `ID n`. This is what separates identical notes on different channels for the RODECaster Pro; there is no device-name special-casing.
- Dispatch is as in 1.10.2: note-on or program change triggers the first pad in the current tab with a matching ID; a control change first checks pad triggers (value > 0 triggers, and a match consumes the event even at value 0), otherwise it sets the volume of every fader whose `midiCc` matches to `value/127`. Note-off is ignored.
- MIDI Learn: for a pad, the first note-on or a CC with value > 0; for a fader, the first control change of any value. Cancel, re-learn and remove are supported. Learn requires a connected device, otherwise the dialog links to Settings → MIDI.
- Changes from 1.10.2: the app polls the device list every 2 s so hotplug appears without pressing Refresh; the selected MIDI device name is saved in settings (`midiDeviceName`) and reconnected at startup and when it reappears; a Disconnect really closes the port.

## Storage

- Database file `padvibe.db` in the app-support directory, which must resolve to the same folder the Flutter app uses: macOS `~/Library/Application Support/com.pro26.pads/`; Windows and Linux the equivalent `path_provider` application-support folder for the same bundle or app id. The audio library is `<appsupport>/pads_audio/`. Logs are `<appsupport>/logs/`.
- Existing schema (version 1) is read as is: tables `pad_groups`, `pads`, `faders`, `settings` with the columns and defaults of 1.10.2 (`pads.output_channels` is a JSON int list; booleans 0/1; settings values are strings). Unrecognized `themeMode` strings fall back to system.
- The app sets `PRAGMA user_version = 2` after one migration that adds `pad_groups.position INTEGER` (initialized from rowid order), fixing unordered tab loading, and turns on `PRAGMA foreign_keys`. A pre-migration backup copy `padvibe.db.v1.bak` is written before the migration runs. The same migration converts `pads.volume` and `faders.volume` from linear gain to fader position with `p = cbrt(gain)` (see Faders, taper and smoothing).
- Saves are incremental and transactional per change (upsert the changed pad, group, fader or setting), not delete-all-and-reinsert. A failed write is logged and shown as a non-blocking notice, never a silent loss.
- The one-time `pads.json` legacy import stays, run only when `pad_groups` is empty.
- Audio library rules are preserved: files are copied in on assign (a name collision becomes `name_<epoch_ms>.ext`); library copies are deleted when a pad is cleared or replaced, or a tab is deleted, provided no other pad references the path; orphans older than 10 minutes are pruned, but only when at least one pad references a library file; files outside the library are never deleted. On load and tab switch a missing path is relocated by basename inside the library or cleared; a path outside the library is copied in.
- Settings keys: `selectedAudioDeviceId`, `selectedAudioDeviceName`, `remoteEndpointUrl`, `webhookIntervalMs` (default 1000), `gridColumns` (default 5; choices 4, 5, 6, 8, 10), `themeMode`, plus new `midiDeviceName`. Master volume stays unpersisted (resets to 1.0) as today.

## Data model

Pad: `name`, `path`, `color` (stored; the grid uses a 12-color palette by index, as today), `isLooping`, `keyboardShortcut` (uppercase key label), `midiNote` (Trigger ID), `volume` (fader position, 1.0 = unity, see Faders, taper and smoothing), `isBackground`, `faderId`, `deviceId` (null follows the global device), `outputChannels` (0-based), `filterType` (`none|lowpass|highpass`), `filterFrequency` (20000.0). Each new group starts with 20 pads named `Pad 1`..`Pad 20`, and the user can append more with the `+ Add pad` tile at the end of the grid or remove any pad with confirmation (a bank always keeps at least one pad; removing a pad shifts the later pads up); the first group has id `default` and name `Default`; other group and fader ids are epoch-ms strings.

Semantics kept: a fader's volume overwrites its linked pads' volumes on link and on every fader move, across all groups, and persists; deleting a fader unlinks pads but they keep their volume; keyboard shortcuts must be unique within the current tab; the last tab cannot be deleted; background pads play and show in the UI but are excluded from `/state` and from the master timer.

## Master timer

Every 100 ms: `remaining = max` over active non-background voices of `duration - elapsed`, where elapsed is the voice cursor; for a looping voice it is `duration - (elapsed mod duration)`, so a looping pad keeps the timer from reaching zero. Displayed `MM:SS` using rounding. The timer overlay urgency colors: more than 30 s primary, 30 s or less orange, 10 s or less red; in the last 5 s the digits blink with a 400 ms half period alternating alpha 1.0 and 0.45.

## Local network surface

All HTTP endpoints are `GET`, success body `OK` text, CORS `*`, `OPTIONS` answered. Port 9696 for HTTP and 9697 for the timer WebSocket, both bound to all IPv4 interfaces (unchanged, because external tools on the LAN use them).

| Path | Behavior |
|---|---|
| `/state` | JSON snapshot (below) |
| `/levels` | `{rms_l, rms_r, peak_l, peak_r}` |
| `/timer` | `{remaining_seconds, formatted_remaining_timer, estimated_completion_timestamp}` (local ISO 8601, no `Z`) |
| `/overlay/timer` | HTML page that connects to the timer WebSocket; query params `size`, `color`, `bg`, `host`, `port`; reconnect 1.5 s ×1.5 up to 15 s |
| `/play/<i>`, `/stop/<i>`, `/stop_all` | as keyboard triggers (play toggles pause/resume) |
| `/volume/master/<v>`, `/volume/pad/<i>/<v>`, `/volume/fader/<i>/<v>` | clamp 0..1; pad and fader changes persist and propagate |
| `/seek/<i>/<fraction>` | clamped 0..1 |
| `/groups`, `/groups/<i>/switch` | list `[{id,name,pad_count}]`; switch stops all audio |
| `/faders` | `[{id,name,volume,midiCc}]` |
| `/audio/devices`, `/audio/devices/<id>/select` | list `[{id,name,is_default,is_selected}]`; select |
| `/midi/devices`, `/midi/devices/<urlencoded name>/connect`, `/midi/refresh` | list `[{name,id,type:"native",connected}]`; connect; rescan |

- `/state`: `global` = `{remaining_timer_seconds, formatted_remaining_timer, estimated_completion_timestamp, master_volume_levels{left,right}, master_volume, active_group{index,id,name}, audio_device{id,name}}`; `pads[]` for the current tab only, skipping background pads: `{id (index in tab), name, color, file_path, keyboard_shortcut, settings{is_looping}, playback{state, position_seconds, duration_seconds, progress_percent}}` with `state` one of `empty`, `stopped`, `playing`, `paused`.
- Compatibility changes (small, deliberate): out-of-range pad, group or fader indices return `400 Invalid index` instead of an unhandled error; `/groups/<i>/switch` with a bad index returns the same 400 instead of a silent `OK`; `state: "paused"` is now reported for a paused pad (1.10.2 could never report it); `duration_seconds` is always filled from the decoded file (or 0 for unreadable), because the cursor makes it free; `/audio/devices` `is_default` is the real system default instead of "the selected one". `/state` gains `global.midi_device`, which the old docs promised. All other fields and names are unchanged.
- A failed bind of 9696 or 9697 is shown in Settings → Diagnostics (an "API unavailable: port in use" row), not just logged.
- Webhook: if `remoteEndpointUrl` is non-empty, every `webhookIntervalMs` POST the `/state` JSON, `Content-Type: application/json`, 2 s timeout, errors swallowed, no retry; the URL must be http or https with a host. This is polling, not an event stream, and stays that way.

## UI

Layout and behavior follow 1.10.2, rebuilt as a Svelte web UI in the Tauri webview. Waveforms and meters are drawn on `<canvas>` elements; everything else is ordinary DOM so text shapes correctly.

**Text and scripts.** All user-entered names (pad, tab, fader, file) must render correctly in Latin, Malayalam, Hindi (Devanagari), Arabic (joined letters, right-to-left) and emoji. The CSS font stack lists the system UI font first and then bundled fallbacks (Noto Sans Malayalam, Noto Sans Devanagari, Noto Sans Arabic, Noto Color Emoji where the OS lacks one), shipped as local files so Linux installs without those fonts still work. Text elements use `dir="auto"` so Arabic names align right-to-left. Pad names and tab chips truncate with an ellipsis and must not clip joined glyphs. A fixture set of sample names in these scripts is part of the UI tests.

- **Splash**: logo, "PadVibe", "Professional Audio Bus Engine", status line and a thin progress bar while the engine opens the saved device; continues when ready, or shows a red error box.
- **Home**: 52 px top bar: logo and name, a segmented bank (tab) control with an add button, then on the right an engine status chip (`Engine ready` green / `Engine starting…` amber / error red; in the browser demo build with sample data and no engine it reads `Demo · sample data` in amber; click opens Settings → Diagnostics), audio output chip with device name and sample rate, MIDI input chip, timer-window button and settings button. Below 900 px width the chips collapse into icon buttons. Main area: a "FOREGROUND" section and a "BACKGROUND" section ("excluded from the API and the master timer"), each with a pad count, in a grid of `clamp(floor((w+10)/(176+10)), 2, preferred)` columns, 10 px gaps, tiles 132 px tall (about 4:3), 20 pads in a new bank, and a dashed `+ Add pad` tile at the end of EACH of the two sections: the foreground one appends a normal pad, the background one appends a pad with the background flag set (dynamic pad count per bank). Right panel 320 px (a drawer below 900 px): the mixer as vertical channel strips (name, fader with a thin accent fill, a slim gradient level meter beside it, percent, and the CC label as `CC7 · Ch1`) plus a Master strip with L/R meters and a peak-hold line, then a small readout of active voices and master peak in dB. Bottom bar 52 px: `n playing`, `REMAINING mm:ss` in the mono face colored by urgency, and a `Stop all` button showing the `Space` key hint.
- **Pad tile**: a flat surface with a 1 px hairline border and 10 px radius; no full-color fills. Top row: an 8 px color dot (the pad's palette hue), the name (tap to rename inline), and a keyboard-shortcut chip in the mono face. Middle: a waveform in the pad's hue, dimmed ahead of the playhead and full strength behind it. Bottom row: a play or pause glyph, the time as `m:ss` or `m:ss / m:ss` in the mono face, and a loop icon. A 2 px progress line runs along the bottom edge. Playing state: green border, a faint green tint, green waveform and time. Empty state: dashed border and `+ Assign sample`. The whole tile is the click target (tap plays or pauses, right-click opens the menu: Assign/Replace file, Rename, Pad settings, Clear pad with confirmation); seeking is done on a thin progress bar along the bottom edge (always visible when the pad has a file; 3 px, growing to 6 px with a small thumb on hover or focus, with a taller invisible hit area; click or drag to seek; keyboard arrows seek ±5 s), and a compact restart / −5 s / +5 s / stop control cluster sits at the right of the bottom row, always visible while the pad is playing or paused and revealed on hover or focus otherwise (never hover-only for a playing pad); the controls never cover the waveform. Small tiles (under 200×150) drop the extras.
- **Pad settings dialog** (max width 560): Playback (volume, loop, mixer fader picker with "New fader…", Background pad), Triggers (key capture where Esc cancels and modifiers are ignored, MIDI Learn), Output (device list with "Default", channel chips 1..N and "Stereo 1+2" when the device has more than 2 channels, and the filter control).
- **Fader dialog**: MIDI Learn, linked-pad chips for the current tab, Delete fader with confirmation.
- **Settings dialog** (max 900×660; left rail 220 px when wide): General (theme System/Light/Dark, grid columns), Audio (device list with Refresh), MIDI (device list with Connect/Disconnect and Refresh), Integrations (first non-loopback IPv4 and `http://<ip>:9696/state` with a copy button, webhook URL with Save), Diagnostics (engine and API status pills, the audio device and stream state, last error, a Restart engine action, the log path with a copy button).
- **Keyboard**: Space stops all; a pad's key plays or pauses it; Shift+key stops it; all ignored while a pad name is being edited; matching is within the current tab; no global hotkeys.
- **Drag and drop**: Tauri's native file-drop event gives the dropped paths and the pointer position; the frontend maps the position to the tile under it. The first dropped file is assigned after validating mp3/wav/ogg/flac; otherwise a toast `Unsupported file type: <name>`. File dialogs use the Tauri dialog plugin.
- **Tabs**: add (prompt), rename (double-click or right-click), delete (right-click with confirmation; the last tab cannot be deleted); switching stops all audio.
- **Theme**: dark (default look), light, or system. Neutral graphite surfaces with one violet accent and green for live audio. Dark: background `#0E0F11`, surface `#141518`, raised `#1A1C20`, hairlines `#23262B` and `#2E3238`, text `#E8EAED`, secondary text `#9AA0A9`, accent `#8B7DFF` (solid `#6C5CE7`), live green `#3DDC84`, stop red `#D13438`. Light: background `#F4F5F7`, surface `#FFFFFF`, raised `#EEF0F3`, hairlines `#E3E6EA` and `#D3D8DE`, text `#14161A`, secondary text `#565D68`, accent `#5B4BDB`, green `#0F9D58`, red `#C62828`. Type: Inter for text, JetBrains Mono for times, endpoints and key chips, with the Noto fallbacks above. Radii: 8 buttons and inputs, 10 pad tiles and cards, 14 dialogs. Meter gradient `#2FBF71` to `#F2B93B` to `#E5484D` at 62%, 82% and 100%. The pad palette is 12 hues, shown as a dot and waveform color only. The visual reference is the canvas at https://claude.ai/artifact/BA361jcGzEmeKgNwptZqJn.
- **Timer overlay**: a separate borderless, resizable, always-on-top Tauri window (label `timer`), opened from the app bar button and closed with its X. Default size 260×56, minimum 200×56; size and position are remembered. It renders the same MM:SS with bold tabular digits at `clamp(0.55*h, 28, 220)`, the urgency colors and the last-5-seconds blink, draws a drag region over the card, and listens to the same `transport` event. On Linux Wayland the always-on-top hint is ignored by the compositor, so there it behaves as a normal window. The OBS page `/overlay/timer` is unchanged.

## Platform behavior

- **Single instance**: the Tauri single-instance plugin; a second launch shows and focuses the running window, then exits with success. The plugin must be registered first so the second launch cannot disturb the first (a fixed 1.10.x bug).
- **Window**: default 1280×720; the window-state plugin remembers size and position (new, small); minimum size 600×420.
- **Linux webview**: needs WebKitGTK 4.1 (`libwebkit2gtk-4.1`) and ALSA. Meter and waveform canvases are drawn only when their values change, with no CSS filters or large shadows over them, to keep WebKitGTK smooth.
- **Logging**: one log per launch at `<appsupport>/logs/padvibe_<epoch_ms>.log`, flushed per line, newest 30 kept; start-up info, errors, a panic hook that writes the message and backtrace, and a 60 s heartbeat with memory use, engine state and API request counts. Engine stalls write a thread-state report to the same log.
- **macOS**: unsandboxed, hardened runtime, entitlements for audio input (device enumeration for some interfaces), network server and client, user-selected file read/write; `NSBluetoothAlwaysUsageDescription` for Bluetooth MIDI; `NSMicrophoneUsageDescription` kept. The binary is signed and notarized with the entitlements applied at signing time (the old "entitlements lost on re-sign" bug). Separate arm64 and x86_64 DMGs plus the Homebrew cask, as today.
- **Windows**: x64 zip with an installer-free exe; needs the WebView2 runtime, which Windows 10/11 normally has, and the installer path bootstraps it if missing. **Linux**: x64 tarball (AppImage is acceptable); needs ALSA (cpal and midir) and WebKitGTK 4.1.
- **Signals**: SIGTERM, SIGINT and SIGHUP on macOS and Linux log and exit cleanly, closing audio streams first.
- **Update check**: none, as today.

## Behavior to preserve (inventory notes)

These 1.10.2 behaviors are intentional and carry over: pause-on-retrigger with stored position, path-keyed state, stop-all on tab switch, 10 ms fade-in with no fade-out or stop fade, 12 s waveform timeout, ±5 s skip, the 20-pads-per-tab layout, the 2 s starting-state expiry, fader volume overwriting pad volume, and the keyboard rules above.

## Testing

- Unit tests: Trigger ID encode/decode against the old values (including the `ID n` fallback); routing and mixing math on synthetic buffers; limiter; cache eviction and mtime invalidation; a test that decoded buffers are never mutated by playback; empty looped file ends; migration v1 to v2 on a fixture database from 1.10.2 with a backup written; library prune rules; API handlers including bounds errors and the `/state` shape with background pads excluded.
- Engine tests run against a null output (a fake cpal-like sink) so they work in CI without audio hardware: rapid trigger/stop storms, device removal mid-play, and a stalled-device case that must not block the UI.
- UI tests (Playwright or Vitest component tests) cover the pad grid, dialogs, keyboard shortcuts and the script fixture set (Latin, Malayalam, Devanagari, Arabic RTL, emoji) for clipping and direction. A manual check on all three webviews confirms meters stay smooth, with WebKitGTK as the one to watch.
- A manual hardware checklist per platform: device hotplug, multi-channel interface routing, RODECaster Pro MIDI pads, Bluetooth MIDI on macOS, drag-and-drop, single-instance relaunch.
- CI builds all four targets and runs the unit tests on macOS arm64, Windows and Linux.

## Calls I made (change any of these)

1. **Mixer with one stream per device** and a limiter on the summed bus, instead of one stream per play. Fixes the wedge class of bugs, but loud overlaps will limit differently from 1.10.2.
2. **True master-bus metering** instead of the old summed-RMS approximation. Meter readings change slightly.
3. **Cursor-based position and timer** instead of wall-clock time.
4. **Implement LPF and HPF** as biquads and bring back the pad control, because the README and database promise them. Delete this to skip filters.
5. **Bounds-check the API and fix small contract bugs** listed under Local network surface; all other endpoints and field names unchanged.
6. **Keep the API and timer socket on all interfaces, no auth**, matching today.
7. **MIDI hotplug polling and remembered device** (new `midiDeviceName` setting).
8. **Database v2 migration** with a backup, a `position` column and foreign keys on.
9. **Tauri 2 with a Svelte frontend and the crate list** under Architecture; `rusqlite` bundled, `axum` for the API.
10. **Per-pad device ids reset on upgrade**: old PortAudio indices cannot be mapped to cpal devices, so upgraded pads follow the global device and a one-time notice says to re-select per-pad devices. The global device carries over by name.
11. **Pre-decode the current tab and a 256-frame default buffer** (target under 20 ms trigger to sound) to avoid a late first hit.
12. **Keep separate arm64 and x86_64 macOS DMGs** rather than a universal binary, to match the existing cask. A universal build via `lipo` is easy to add.

## Decisions made by the owner

1. **Non-Latin names are required** (Malayalam, Hindi, Arabic). Result: egui dropped, Tauri chosen.
2. **Timer overlay**: a real always-on-top window, plus the existing OBS page.
3. **Filters**: ship low-pass and high-pass (call 4).
4. **API exposure**: keep all interfaces, no authentication (call 6). The risk that any web page the user visits can call the API through open CORS is known and accepted.

## Left to the builder

Module layout inside the crate; Svelte component structure and state store; canvas drawing details; file-dialog and drag-drop plumbing per platform; ring-buffer sizes and decoder thread priorities; the exact biquad implementation and coefficient smoothing; installer and CI workflow details; app icon handling; choice of resampler quality settings.
