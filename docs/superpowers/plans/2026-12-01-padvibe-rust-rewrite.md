# PadVibe Rust Rewrite Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the Flutter UI and Python sidecar with one native Tauri 2 application (Rust core, Svelte UI) that keeps every PadVibe 1.10.2 behavior listed in the spec and upgrades existing user data in place.

**Architecture:** A Rust core crate owns audio (cpal per-device mixer streams fed by a lock-free command queue), MIDI (midir), SQLite storage, a `Controller` holding all app semantics, and an axum HTTP/WebSocket surface. A Svelte frontend is a thin view: it calls Tauri commands and renders `state`, `transport` and `levels` events. All inputs (UI, keyboard, MIDI, HTTP) go through the same `Controller` methods.

**Tech Stack:** Rust (tauri 2, cpal, symphonia, rubato, rtrb, midir, rusqlite bundled, axum, tokio, tokio-tungstenite, reqwest rustls, tracing), Svelte + TypeScript + Vite, Vitest, Playwright, GitHub Actions.

**Spec:** `docs/superpowers/specs/2026-12-01-rust-rewrite-design.md` (visual reference: https://claude.ai/artifact/BA361jcGzEmeKgNwptZqJn). Executors read both. The old Flutter and Python code stays untouched; it is the behavioral reference (`lib/app/**`, `sidecar/**`).

## Global Constraints

Every task's requirements include these, verbatim from the spec:

- Project at `padvibe-rs/`; Rust crate package `padvibe` (lib `padvibe_lib`) in `padvibe-rs/src-tauri/`; frontend in `padvibe-rs/ui/`. Run Rust tests from `padvibe-rs/src-tauri` with `cargo test`; UI tests from `padvibe-rs/ui` with `npm test`.
- Bundle id `com.pro26.pads`; product name `PadVibe`; macOS minimum 10.15; targets macOS aarch64 and x86_64, Windows x64, Linux x64.
- Database `padvibe.db` in the same app-support folder as the Flutter app; audio library `<appsupport>/pads_audio/`; logs `<appsupport>/logs/padvibe_<epoch_ms>.log`, newest 30 kept.
- DB v1 schema read as-is; `PRAGMA user_version = 2` after migration adding `pad_groups.position INTEGER`, `pads.device_name TEXT`, `PRAGMA foreign_keys` on, backup `padvibe.db.v1.bak` written first.
- Trigger IDs: note `10000 + ch*200 + note`; control change `30000 + ch*200 + cc`; program change `50000 + ch*200 + program`; channel 0-based; display `Note n (Ch c+1)`, `CC n (Ch c+1)`, `PC n (Ch c+1)`, below 10000 `ID n`.
- Audio: formats mp3, wav, ogg, flac; decoded f32; cache budget 600 MB; a file whose decoded size (`frames*channels*4`) exceeds 100 MB streams; 10 ms linear fade-in, no fade-out; limiter is `tanh` on the summed bus; default buffer 256 frames; no allocation, locks, logging or I/O in the audio callback; a voice never ends itself in the callback beyond setting `finished`.
- Timing constants: starting-state expiry 2 s; tab-switch play block 100 ms; global device change debounce 400 ms; per-pad device change debounce 300 ms; stream open retry once after 200 ms; engine stall deadline 5 s; device restore 10 tries at 500 ms; MIDI device poll 2 s; skip ±5 s; master timer tick 100 ms; `transport` event 20 Hz; `levels` event 30 Hz; waveform 100 points.
- Ports: HTTP 9696 and timer WebSocket 9697, both all IPv4 interfaces, no auth, CORS `*`; all endpoints `GET`, success body `OK`; webhook POST every `webhookIntervalMs` (default 1000), 2 s timeout, errors swallowed.
- Settings keys: `selectedAudioDeviceId`, `selectedAudioDeviceName`, `remoteEndpointUrl`, `webhookIntervalMs`, `gridColumns` (4, 5, 6, 8, 10; default 5), `themeMode` (stored as `ThemeMode.system|light|dark`), `midiDeviceName`.
- 20 pads per new bank named `Pad 1`..`Pad 20`; first bank id `default`, name `Default`; other bank and fader ids are epoch-ms strings; the last bank cannot be deleted.
- UI must render Latin, Malayalam, Devanagari, Arabic (RTL) and emoji names without clipping; text elements use `dir="auto"`; fonts bundled locally.
- Theme tokens, type and radii exactly as in the spec's Theme bullet; no CSS filters or large shadows over canvases (WebKitGTK).
- Never commit to `master` directly; work on branch `feat/rust-rewrite`. Do not delete the Flutter or Python code.

## Review Focus

Failure modes the spec implies but no feature task would test on its own. Each is pinned by a test in the task named in brackets.

1. A pad pointing at a corrupt, zero-length or unsupported audio file, or a path with spaces, non-ASCII characters or a missing parent folder: it must fail cleanly, clear the `starting` state, and never crash or wedge the engine. [Task 6, Task 12]
2. No output device at all, a device unplugged mid-play, or a device that hangs on open: the app still starts, the API stays up, the UI shows an engine error and stays responsive. [Task 11]
3. Hostile or malformed API input: non-numeric, negative or huge indexes, `NaN` and out-of-range fractions or volumes, an over-long URL-encoded MIDI device name, port 9696 already in use. [Task 16, Task 17]
4. A database that is odd: `NULL` in optional columns, duplicate or empty bank ids, a `user_version` newer than 2 (a downgrade), a read-only app-support folder, a pad whose stored `output_channels` is invalid JSON. [Task 3, Task 4]
5. Unusual audio shapes: mono, 6- and 8-channel files, 96 kHz sources on a 44.1 kHz device, a looping file shorter than one buffer, and ten pads fired in the same block. [Task 7, Task 9]

---

## Tasks

Tasks are ordered by dependency (a task only uses interfaces from earlier tasks). Names used across tasks are defined in each task's Interfaces block.

### Task 1: Project scaffold, paths, logging, CI

**Files:**
- Create: `padvibe-rs/src-tauri/{Cargo.toml,build.rs,tauri.conf.json,capabilities/default.json,src/main.rs,src/lib.rs,src/paths.rs,src/logging.rs}`
- Create: `padvibe-rs/ui/{package.json,vite.config.ts,svelte.config.js,tsconfig.json,index.html,src/main.ts,src/App.svelte}`
- Create: `.github/workflows/padvibe-rs-ci.yml`

**Interfaces:**
- Produces: `paths::app_support_dir() -> PathBuf`; `paths::db_path()`, `paths::library_dir()`, `paths::logs_dir()` (each `-> PathBuf`); `logging::init(logs_dir: &Path, keep: usize) -> logging::Guard`.

- [ ] **Step 1:** On branch `feat/rust-rewrite`, scaffold a Tauri 2 + Svelte + TypeScript + Vite project at `padvibe-rs/` (window 1280×720, min 600×420, bundle id `com.pro26.pads`, product `PadVibe`). Frontend dev server on a fixed port; `ui/` is the frontend dist source.
- [ ] **Step 2: Write failing tests** in `paths.rs`: `macos_path_matches_flutter` asserts `app_support_dir()` on macOS equals `$HOME/Library/Application Support/com.pro26.pads`; `windows_and_linux_paths_documented` is a `cfg`-gated test that asserts the Windows path is `%APPDATA%\<CompanyName>\<ProductName>` and Linux `~/.local/share/<application id>` using the values found in Step 3. In `logging.rs`: `keeps_newest_30_logs` creates 35 files `padvibe_<n>.log` and asserts only the 30 newest remain after `init`; `panic_hook_writes_backtrace` triggers a caught panic and asserts the log contains the message.
- [ ] **Step 3:** Read `windows/runner/Runner.rc` (CompanyName, ProductName) and `linux/CMakeLists.txt` (`APPLICATION_ID`) in the old project to pin the exact Windows and Linux folder names; encode them as constants in `paths.rs`.
- [ ] **Step 4:** Run `cargo test paths logging` in `padvibe-rs/src-tauri`. Expected: FAIL, then implement `paths.rs` (pure functions over an injectable home/appdata base so tests need no real folders) and `logging.rs` (tracing-appender file, flush per line, prune to `keep`, panic hook, 60 s heartbeat stub). Re-run. Expected: PASS.
- [ ] **Step 5:** Add `.github/workflows/padvibe-rs-ci.yml`: matrix `macos-14`, `macos-13`, `windows-latest`, `ubuntu-22.04`; on Ubuntu install `libwebkit2gtk-4.1-dev libasound2-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`; run `cargo test` and `npm ci && npm test`. Expected: workflow file validates (`actionlint` or `gh workflow view` after push).
- [ ] **Step 6: Commit** `git add padvibe-rs .github && git commit -m "feat(rs): scaffold Tauri project, app paths and logging"`.

### Task 2: Trigger IDs

**Files:**
- Create: `padvibe-rs/src-tauri/src/trigger_id.rs`

**Interfaces:**
- Produces: `enum MidiKind { Note, ControlChange, ProgramChange }`; `fn encode(kind: MidiKind, channel: u8, number: u8) -> i64`; `fn decode(id: i64) -> Option<(MidiKind, u8, u8)>` (`None` below 10000); `fn display_name(id: i64) -> String`.

- [ ] **Step 1: Write failing tests:** `encodes_known_values` (`encode(Note,0,60)==10060`, `encode(Note,9,36)==11836`, `encode(ControlChange,0,7)==30007`, `encode(ControlChange,15,127)==33127`, `encode(ProgramChange,2,5)==50405`); `decode_roundtrips_all_channels_and_numbers` (loop 3 kinds × 16 channels × 128 numbers); `display_names` (`10060` → `Note 60 (Ch 1)`, `30007` → `CC 7 (Ch 1)`, `50405` → `PC 5 (Ch 3)`, `42` → `ID 42`, `9999` → `ID 9999`); `ranges_never_collide` (every encoded value maps back to its kind).
- [ ] **Step 2:** Run `cargo test trigger_id`. Expected: FAIL (module missing).
- [ ] **Step 3:** Implement the three functions. Decode order is `>=50000` program change, `>=30000` control change, `>=10000` note, matching `getDisplayNameForId` in `lib/app/service/midi_interface_service.dart`.
- [ ] **Step 4:** Run `cargo test trigger_id`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rs): trigger id encoding`.

### Task 3: Models and storage open/migrate/load

**Files:**
- Create: `src/model.rs`, `src/storage/mod.rs`, `src/storage/migrate.rs`, `tests/fixtures/make_v1_fixture.rs` (helper building a v1 DB), `tests/storage_migrate.rs`

**Interfaces:**
- Produces (model.rs): `enum FilterType { None, LowPass, HighPass }` (serde strings `none|lowpass|highpass`); `struct Pad { name: String, path: Option<String>, color: Option<i64>, is_looping: bool, keyboard_shortcut: Option<String>, midi_note: Option<i64>, volume: f64, is_background: bool, fader_id: Option<String>, device_id: Option<i64>, device_name: Option<String>, output_channels: Option<Vec<u32>>, filter_type: FilterType, filter_frequency: f64 }` with `Pad::empty(n: usize) -> Pad` (`Pad n`, volume 1.0, filter none/20000.0, color `0xFFB0BEC5`); `struct PadGroup { id: String, name: String, pads: Vec<Pad> }`; `struct Fader { id: String, name: String, volume: f64, midi_cc: Option<i64> }`; `enum ThemeMode { System, Light, Dark }`; `struct Settings { selected_audio_device_id: Option<i64>, selected_audio_device_name: Option<String>, remote_endpoint_url: String, webhook_interval_ms: u64, grid_columns: u8, theme_mode: ThemeMode, midi_device_name: Option<String> }`.
- Produces (storage): `struct OpenReport { migrated_from: Option<i32>, reset_pad_devices: usize }`; `enum StorageError { NewerVersion(i32), Sqlite(rusqlite::Error), Io(std::io::Error) }`; `Storage::open(dir: &Path) -> Result<(Storage, OpenReport), StorageError>`; `load_groups(&self) -> Result<Vec<PadGroup>>`, `load_faders(&self) -> Result<Vec<Fader>>`, `load_settings(&self) -> Result<Settings>`.

- [ ] **Step 1: Write failing tests** in `tests/storage_migrate.rs` against a fixture v1 DB that has: group `default` and one epoch-id group; pads with `device_id = 3` and `output_channels = '[0,1]'`, a pad with `NULL` in every optional column, a pad with `output_channels = 'not json'`, a fader, settings `themeMode = 'ThemeMode.dark'`, `gridColumns = '6'`. Tests: `v1_opens_and_migrates_to_user_version_2` (backup `padvibe.db.v1.bak` exists and is byte-identical to the original; `OpenReport.migrated_from == Some(1)`); `groups_load_in_original_order_via_position` (position initialized from rowid order); `pad_devices_reset_on_upgrade` (`device_id` null, `output_channels` null for rows that had `device_id`; `reset_pad_devices == 1`; the global `selectedAudioDeviceName` untouched); `null_and_invalid_columns_use_defaults` (invalid JSON channels → `None`, nulls → defaults, no error); `theme_unknown_string_is_system`; `future_version_is_refused` (`user_version = 3` → `Err(NewerVersion(3))` and the file is not modified); `legacy_pads_json_imported_only_when_empty` (reuse the shape in `storage_service.dart:177-219`); `read_only_folder_reports_io_error` (no panic).
- [ ] **Step 2:** Run `cargo test --test storage_migrate`. Expected: FAIL.
- [ ] **Step 3:** Implement `model.rs` and `storage` (rusqlite bundled). `open` creates a fresh v2 schema when no file exists; otherwise reads `user_version` (0 with tables present = v1), writes the backup, then migrates in one transaction. `load_groups` orders by `position`, pads by `idx`. Settings values parse from strings; `webhook_interval_ms` defaults 1000.
- [ ] **Step 4:** Run `cargo test --test storage_migrate`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rs): models and storage with v1 to v2 migration`.

### Task 3b: Volume position migration (added after user feedback: analog-style faders)

**Files:** Modify `src/storage/migrate.rs`; Test `tests/storage_migrate.rs`.

**Interfaces:** Produces: the v1→v2 migration additionally sets `pads.volume = cbrt(volume)` and `faders.volume = cbrt(volume)` (clamped to `[0,1]`, NULL stays NULL/default 1.0, NaN/negative → 0, > 1 → 1).

- [ ] **Step 1:** Write failing tests `migration_converts_linear_volume_to_fader_position` (0.125 → 0.5, 1.0 → 1.0, 0.0 → 0.0, 0.5 → 0.7937), `migration_clamps_invalid_volumes`, and `second_open_does_not_convert_again` (idempotent: user_version 2 never reconverts).
- [ ] **Step 2:** Run `cargo test --test storage_migrate`; expect FAIL. Implement inside the existing migration transaction. Run again; expect PASS.
- [ ] **Step 3: Commit** `feat(rs): migrate linear volumes to fader positions`.

### Task 4: Incremental saves

**Files:**
- Modify: `src/storage/mod.rs`
- Test: `tests/storage_save.rs`

**Interfaces:**
- Consumes: Task 3 types.
- Produces: `save_group(&self, group: &PadGroup, position: usize) -> Result<()>` (upsert group row and all its pads in one transaction); `save_pad(&self, group_id: &str, idx: usize, pad: &Pad) -> Result<()>`; `delete_group(&self, id: &str) -> Result<()>` (pads removed via foreign keys); `save_fader(&self, f: &Fader)`, `delete_fader(&self, id: &str)`; `set_setting(&self, key: &str, value: &str)`; `save_settings(&self, s: &Settings)`.

- [ ] **Step 1: Write failing tests:** `save_pad_updates_only_that_row` (other pads' rows untouched, checked via rowid); `delete_group_cascades_pads` (foreign keys on); `group_positions_roundtrip_after_reorder`; `settings_roundtrip_keeps_flutter_formats` (`themeMode` stored `ThemeMode.dark`, ints as strings); `failed_write_returns_error_not_panic` (open the DB read-only via a second connection pragma `query_only`).
- [ ] **Step 2:** Run `cargo test --test storage_save`. Expected: FAIL.
- [ ] **Step 3:** Implement with prepared upserts (`INSERT ... ON CONFLICT`). `pads` uses `(group_id, idx)` as the logical key, so add a unique index in the v2 migration if not present.
- [ ] **Step 4:** Run the tests. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rs): incremental transactional saves`.

### Task 5: Audio library

**Files:**
- Create: `src/storage/library.rs`
- Test: `tests/library.rs`

**Interfaces:**
- Produces: `struct Library { dir: PathBuf }`; `Library::new(dir) -> Library`; `import(&self, src: &Path) -> io::Result<PathBuf>` (copy in; collision → `name_<epoch_ms>.ext`); `is_inside(&self, p: &Path) -> bool`; `remove_if_unreferenced(&self, p: &Path, referenced: &HashSet<PathBuf>) -> io::Result<bool>`; `prune(&self, referenced: &HashSet<PathBuf>, now: SystemTime) -> io::Result<usize>`; `relocate(&self, missing: &Path) -> Option<PathBuf>` (same basename inside the library).

- [ ] **Step 1: Write failing tests:** `import_copies_and_renames_on_collision`; `import_handles_unicode_and_spaces_in_names` (`കൈയടി 01.mp3`, `مقدمة.wav`); `files_outside_library_never_deleted`; `remove_keeps_file_still_referenced`; `prune_skips_when_nothing_references_the_library` (the spec's safety rule); `prune_removes_only_unreferenced_older_than_10_minutes`; `relocate_finds_basename`.
- [ ] **Step 2:** Run `cargo test --test library`. Expected: FAIL.
- [ ] **Step 3:** Implement. Time is injected (`now` parameter) so tests do not sleep.
- [ ] **Step 4:** Run. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rs): audio library rules`.

### Task 6: Decode, cache, waveform

**Files:**
- Create: `src/audio/mod.rs`, `src/audio/decode.rs`, `src/audio/cache.rs`, `src/audio/waveform.rs`
- Test: `tests/audio_decode.rs` with small generated fixtures (write wav/flac/ogg/mp3 samples via test helpers or checked-in files under `tests/fixtures/audio/`)

**Interfaces:**
- Produces: `struct Decoded { samples: Arc<[f32]>, channels: u16, sample_rate: u32, frames: usize }`; `enum DecodeError { Unsupported, Corrupt(String), Empty, Io(io::Error) }`; `fn decode_file(path: &Path) -> Result<Decoded, DecodeError>`; `fn probe_info(path: &Path) -> Result<(u16 /*channels*/, u32 /*rate*/, Option<usize> /*frames*/), DecodeError>`; `enum Loaded { Cached(Arc<Decoded>), Stream(StreamInfo) }` with `struct StreamInfo { path: PathBuf, channels: u16, sample_rate: u32, frames: usize }`; `struct AudioCache`; `AudioCache::new(budget_bytes: usize, stream_threshold_bytes: usize) -> Self` (production values 600 MB and 100 MB); `get_or_load(&mut self, path: &Path) -> Result<Loaded, DecodeError>`; `evict(&mut self, path: &Path)`; `fn waveform(path: &Path, points: usize) -> Result<(Vec<f32>, f64), DecodeError>` (peaks 0..1, duration seconds).

- [ ] **Step 1: Write failing tests:** `decodes_wav_flac_ogg_mp3_to_f32`; `corrupt_file_is_error_not_panic`; `zero_length_file_is_empty_error`; `unsupported_extension_is_unsupported`; `path_with_spaces_and_unicode_decodes`; `mono_and_8_channel_report_channels`; `cache_hits_return_same_arc`; `cache_invalidates_on_mtime_or_size_change`; `cache_evicts_lru_over_budget_but_keeps_one_entry`; `over_threshold_returns_stream_and_is_not_cached` (threshold lowered to 1 KB in the test); `decoded_buffer_is_never_mutated` (hash samples before and after a later mix in Task 7's test helper; here assert the `Arc<[f32]>` is the only owner type exposed immutably); `waveform_100_points_normalized_with_block_max_abs` (a known ramp yields the expected peaks; `block = max(1, frames/100)`; `n = min(points, frames/block)`).
- [ ] **Step 2:** Run `cargo test --test audio_decode`. Expected: FAIL.
- [ ] **Step 3:** Implement with symphonia (mp3, wav, ogg/vorbis, flac, pcm). Frame count from codec params when present; when absent (some mp3), decode and fall back to streaming if the running decoded size passes the threshold.
- [ ] **Step 4:** Run. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rs): decode, LRU cache and waveform`.

### Task 7: Mixer core (pure DSP)

**Files:**
- Create: `src/audio/mixer.rs`, `src/audio/biquad.rs`
- Test: `tests/mixer.rs`

**Interfaces:**
- Produces: `trait Source: Send { fn read(&mut self, dst: &mut [f32], frames: usize) -> usize; fn cursor_frames(&self) -> usize; fn seek(&mut self, frame: usize); fn total_frames(&self) -> usize; fn channels(&self) -> usize; }`; `struct MixVoice { source: Box<dyn Source>, volume: f32, looping: bool, out_channels: Option<Vec<u32>>, filter: Filter, fade_pos: usize, fade_total: usize, finished: bool, id: u64 }` with `MixVoice::new(id, source, params: VoiceParams, sample_rate: u32)`; `struct BlockLevels { peak_l: f32, peak_r: f32, rms_l: f32, rms_r: f32 }`; `fn mix_block(voices: &mut [MixVoice], master_volume: f32, out: &mut [f32], out_channels: usize) -> BlockLevels`; `struct Filter` (biquad low/high-pass, 12 dB/oct, `Filter::new(FilterType, cutoff_hz: f32, sample_rate: f32)`, `process(&mut self, x: f32) -> f32`, pass-through for `None`); `fn route_into(voice_frame: &[f32], out_frame: &mut [f32], list: Option<&[u32]>)`.

- [ ] **Step 1: Write failing tests:** `mono_duplicates_to_ch0_and_ch1`; `equal_channel_counts_copy_straight`; `unequal_copies_min_channels`; `explicit_list_routes_i_mod_in_channels_and_ignores_out_of_range_targets`; `six_and_eight_channel_sources_on_stereo_output`; `fade_in_is_10ms_linear_and_there_is_no_fade_out`; `voices_sum_then_tanh_applies_once_on_the_bus` (two voices at 0.9 stay below 1.0 after the limiter and equal `tanh(sum)`); `master_and_voice_volume_multiply`; `loop_wraps_without_gaps_and_short_loop_under_one_buffer_fills_block`; `empty_looped_source_finishes_after_two_empty_wraps`; `finished_voice_outputs_silence_and_sets_flag_only`; `levels_peak_and_rms_for_channels_0_and_1`; `lowpass_attenuates_above_cutoff_and_highpass_below` (sine at 8 kHz vs 4.2 kHz cutoff: output RMS ratio under 0.5 for LPF, near 1 for HPF); `filter_none_is_bit_exact_passthrough`; `mix_block_does_not_allocate` (use a counting global allocator guarded to the test thread and assert zero allocations during the call after setup).
- [ ] **Step 2:** Run `cargo test --test mixer`. Expected: FAIL.
- [ ] **Step 3:** Implement. `mix_block` takes preallocated scratch inside each voice; no `Vec` growth, no locks. Biquad coefficients from the RBJ cookbook with Q = 0.7071; cutoff clamped to 20 Hz..0.45×sample rate.
- [ ] **Step 4:** Run. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rs): mixer core and biquad filters`.

### Task 8: Sources (cached resampled and streamed)

**Files:**
- Create: `src/audio/source.rs`, `src/audio/stream_source.rs`
- Test: `tests/sources.rs`

**Interfaces:**
- Consumes: `Source` (Task 7), `Decoded`/`StreamInfo` (Task 6).
- Produces: `struct CachedSource` implementing `Source` over `Arc<Decoded>` with `CachedSource::new(decoded: Arc<Decoded>, device_rate: u32) -> CachedSource` (resamples once with rubato when rates differ, off the audio thread, keeping an immutable `Arc<[f32]>`); `struct StreamSource` implementing `Source` with `StreamSource::open(info: StreamInfo, device_rate: u32, ring_frames: usize) -> io::Result<StreamSource>` (a decoder thread fills an rtrb ring; `read` never blocks and returns fewer frames on underrun).

- [ ] **Step 1: Write failing tests:** `cached_source_reads_all_frames_then_zero`; `seek_clamps_to_zero_and_total_frames`; `resample_96k_to_44k_keeps_duration_within_one_ms`; `cursor_reports_frames_in_device_rate`; `stream_source_underrun_returns_short_read_never_blocks` (decoder thread paused); `stream_source_seek_restarts_decoder_at_frame`; `stream_source_drop_stops_decoder_thread`.
- [ ] **Step 2:** Run `cargo test --test sources`. Expected: FAIL.
- [ ] **Step 3:** Implement. Ring size is the builder's choice; the decoder thread is joined on drop.
- [ ] **Step 4:** Run. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rs): cached and streamed sources`.

### Task 9: Engine (command queue, voices, events) on a null sink

**Files:**
- Create: `src/audio/engine.rs`, `src/audio/sink.rs`
- Test: `tests/engine.rs`

**Interfaces:**
- Consumes: Tasks 6, 7, 8.
- Produces:
  - `struct DeviceInfo { id: i64, name: String, host_api: String, channels: u16, is_default: bool }`
  - `type RenderFn = Box<dyn FnMut(&mut [f32]) + Send>`
  - `trait SinkFactory: Send + Sync { fn list(&self) -> Vec<DeviceInfo>; fn default_name(&self) -> Option<String>; fn open(&self, name: &str, buffer_frames: u32, render: RenderFn) -> Result<Box<dyn OutputSink>, SinkError>; }`
  - `trait OutputSink: Send { fn sample_rate(&self) -> u32; fn channels(&self) -> u16; fn name(&self) -> String; }`
  - `struct NullSinkFactory` (test double: devices configurable; `pump(device: &str, frames: usize) -> Vec<f32>` runs the render closure like a hardware callback)
  - `struct PlayRequest { path: String, device_name: Option<String>, volume: f32, looping: bool, output_channels: Option<Vec<u32>>, filter_type: FilterType, filter_hz: f32, start_seconds: f64 }`
  - `enum EngineEvent { VoiceStarted { voice: u64, path: String, duration_s: f64 }, VoiceFinished { voice: u64, path: String }, PlayFailed { path: String, reason: String }, DevicesChanged, EngineError(String), Wedged }`
  - `struct VoiceInfo { voice: u64, path: String, position_s: f64, duration_s: f64, looping: bool }`; `struct EngineSnapshot { voices: Vec<VoiceInfo>, levels: BlockLevels }`
  - `struct EngineHandle` (Clone) with `play(&self, PlayRequest) -> u64` (returns voice id at once; `VoiceStarted` follows when ready), `stop_path(&self, path: &str)`, `stop_all(&self)`, `seek_path(&self, path: &str, seconds: f64)`, `set_looping(&self, path: &str, on: bool)`, `set_volume(&self, path: &str, volume: f32)`, `set_master_volume(&self, v: f32)`, `unload(&self, path: &str)`, `snapshot(&self) -> EngineSnapshot`, `events(&self) -> crossbeam_channel::Receiver<EngineEvent>`, `Engine::start(factory: Arc<dyn SinkFactory>, settings: EngineSettings) -> EngineHandle` with `EngineSettings { buffer_frames: u32 (default 256), open_deadline: Duration (default 5 s) }`.

- [ ] **Step 1: Write failing tests:** `play_emits_started_then_finished` (short wav, pump until done); `stop_path_stops_all_voices_for_that_path`; `two_pads_same_path_share_stop`; `pause_position_is_cursor_based` (play, pump 0.5 s, snapshot position within one buffer of 0.5 s); `seek_sets_cursor_and_clears_finished`; `loop_toggle_applies_live`; `callback_never_removes_voices` (after `finished`, voice stays in the snapshot until the engine thread reaps it, and reaping happens on the engine thread, not inside `pump`); `ten_voices_same_block_mix_without_overflow`; `corrupt_file_emits_play_failed_and_engine_keeps_working`; `missing_file_emits_play_failed`; `master_volume_scales_output`; `unload_stops_and_evicts`; `trigger_stop_storm_1000_cycles_does_not_deadlock` (2 s timeout).
- [ ] **Step 2:** Run `cargo test --test engine`. Expected: FAIL.
- [ ] **Step 3:** Implement. The engine thread owns the cache and sinks; commands reach the audio render closure through an `rtrb` SPSC queue; voice cursors and finished flags are `Arc<Atomic*>` read by `snapshot`; levels are atomics written by the render closure. `play` decodes on the engine thread (never the caller's).
- [ ] **Step 4:** Run. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rs): audio engine on a null sink`.

### Task 9b: Gain taper and per-sample gain smoothing (added after user feedback)

**Files:** Create `src/audio/taper.rs`; Modify `src/audio/mixer.rs`, `src/audio/engine.rs`, `src/audio/mod.rs`; Test `tests/taper.rs`, `tests/mixer.rs`.

**Interfaces:** Produces: `taper::position_to_gain(p: f32) -> f32` (`p.clamp(0,1)^3`, NaN → 0), `taper::gain_to_position(g: f32) -> f32` (`cbrt`), `taper::position_to_db(p: f32) -> f32` (`60*log10(p)`, `-inf` at 0); in the mixer a `Smoothed` gain per voice and for the master (one-pole, time constant 10 ms, snap within 1e-5, no allocation), set through the existing volume commands (the engine still receives GAIN, the controller applies the taper).

- [ ] **Step 1:** Write failing tests: `taper_known_points` (p=1→1.0, .9→0.729, .75→0.4219, .5→0.125, .25→0.015625, 0→0.0, NaN→0.0, 2.0→1.0, -1→0.0; dB at 0.5 = -18.06 dB), `taper_roundtrip`, `gain_step_has_no_zipper` (a 0→1 gain step produces a monotonic sample ramp whose largest sample-to-sample gain difference is below 1/(0.010·sr)·1.5 and reaches 99% within 50 ms at 48 kHz), `midi_staircase_is_smooth` (feed 128 target steps 1/127 apart every 10 ms, assert the output gain curve has no step larger than the single-step delta), `new_voice_starts_at_target_gain`, `smoother_does_not_allocate` (reuse the counting allocator test), `master_volume_is_smoothed`.
- [ ] **Step 2:** Run `cargo test --test taper --test mixer`; expect FAIL. Implement; run again; expect PASS.
- [ ] **Step 3: Commit** `feat(rs): audio taper and smoothed gain`.

### Task 10: Devices, cpal sink, recovery, stall handling

**Files:**
- Create: `src/audio/cpal_sink.rs`, `src/audio/devices.rs`
- Modify: `src/audio/engine.rs`
- Test: `tests/devices.rs`

**Interfaces:**
- Consumes: `SinkFactory`, `Engine` (Task 9).
- Produces: `struct CpalSinkFactory` implementing `SinkFactory` (one host API per platform: CoreAudio, WASAPI, ALSA); `fn number_devices(raw: Vec<DeviceInfo>) -> Vec<DeviceInfo>` (sorted by name, ids `0..n`, renumbered on every enumeration); `EngineHandle::select_device(&self, name: Option<String>)`, `EngineHandle::devices(&self) -> Vec<DeviceInfo>`, `EngineHandle::refresh_devices(&self)`.

- [ ] **Step 1: Write failing tests** (all with `NullSinkFactory` plus a `FaultySinkFactory` that can fail, fail once, or block forever on `open`): `ids_are_sorted_by_name_and_renumbered`; `duplicate_host_api_devices_filtered`; `open_fail_once_retries_after_200ms_then_succeeds`; `open_fail_twice_while_idle_rebuilds_host_and_resolves_by_name`; `open_fail_while_playing_falls_back_to_default_device_with_2_channels`; `device_removed_mid_play_reports_voices_stopped_and_engine_survives`; `no_devices_at_all_engine_starts_and_reports_engine_error` (play returns a `PlayFailed`, `snapshot` works); `hanging_open_returns_within_deadline_and_emits_wedged` (deadline set to 200 ms; the call must not block the caller thread; subsequent `play` on another device works); `selection_resolves_by_name_then_id_with_10_retries_at_500ms` (injected clock, no real sleeps).
- [ ] **Step 2:** Run `cargo test --test devices`. Expected: FAIL.
- [ ] **Step 3:** Implement `CpalSinkFactory` (cpal `build_output_stream` with `BufferSize::Fixed(256)` where supported, else default). Run open/close on a helper thread joined with `recv_timeout(open_deadline)`; on timeout abandon the helper, mark the device dead, emit `Wedged`, rebuild engine state. Never call teardown from inside the render closure.
- [ ] **Step 4:** Run. Expected: PASS. Then run a manual smoke on this machine: `cargo run --example beep` (small example in `examples/beep.rs` playing a 440 Hz tone through `CpalSinkFactory`) and hear it.
- [ ] **Step 5: Commit** `feat(rs): cpal sink, device selection and recovery`.

### Task 11: Controller core, playback semantics

**Files:**
- Create: `src/controller.rs`, `src/clock.rs`, `src/snapshot.rs`
- Test: `tests/controller_playback.rs`

**Interfaces:**
- Consumes: `EngineHandle`, `PlayRequest`, `EngineEvent` (Task 9); `Storage` (Task 4).
- Produces:
  - `trait Clock: Send + Sync { fn now(&self) -> Instant; }` with `SystemClock` and a `ManualClock` test double (`advance(Duration)`).
  - `trait Emitter: Send + Sync { fn state(&self, s: &StateSnapshot); fn transport(&self, t: &TransportSnapshot); fn levels(&self, l: &LevelsSnapshot); fn notice(&self, message: &str); }` plus `RecordingEmitter` test double.
  - `enum PadState { Empty, Stopped, Starting, Playing, Paused }`
  - `struct Controller` with `Controller::new(storage: Storage, engine: EngineHandle, emitter: Arc<dyn Emitter>, clock: Arc<dyn Clock>) -> Controller`; `play_pad(&mut self, i: usize)`, `stop_pad(&mut self, i: usize)`, `stop_all(&mut self)`, `seek_pad(&mut self, i: usize, fraction: f64)`, `skip_pad(&mut self, i: usize, seconds: f64)`, `restart_pad(&mut self, i: usize)`, `switch_tab(&mut self, i: usize)`, `update_pad_volume(&mut self, i: usize, v: f64)` (v is a fader POSITION; the controller sends `taper::position_to_gain(v)` to the engine), `update_master_volume(&mut self, v: f64)`, `handle_engine_event(&mut self, e: EngineEvent)`, `tick(&mut self)` (expiry timers, debounces), `state_snapshot(&self) -> StateSnapshot`, `transport_snapshot(&self) -> TransportSnapshot`; errors are values, never panics; index arguments return `Err(CtlError::InvalidIndex)`.
  - `struct StateSnapshot` and `TransportSnapshot` are `serde::Serialize` (fields as the UI needs: groups with pads, faders, settings, active group index, pad states, positions, durations, remaining timer).

- [ ] **Step 1: Write failing tests** (`NullSinkFactory` + `ManualClock` + `RecordingEmitter`): `play_then_play_again_pauses_and_stores_cursor_then_resumes_there`; `stop_clears_stored_position`; `two_pads_same_path_share_state`; `pad_with_no_path_does_nothing`; `missing_file_clears_path_and_saves`; `play_marks_starting_until_voice_started`; `repeat_trigger_while_starting_is_ignored`; `starting_expires_after_2s_without_confirmation`; `play_failed_clears_starting_and_emits_notice` (corrupt file; Review Focus 1); `switch_tab_stops_all_and_ignores_plays_for_100ms`; `stop_all_stops_everything`; `bad_indexes_are_errors_not_panics` (usize::MAX, out of range); `update_pad_volume_persists_and_applies_live`; `rapid_trigger_storm_never_creates_duplicate_voices` (100 plays of one pad in one tick → one voice).
- [ ] **Step 2:** Run `cargo test --test controller_playback`. Expected: FAIL.
- [ ] **Step 3:** Implement. State is keyed by path; `Starting` entries record the clock instant; `handle_engine_event` is the only place voice confirmations and finishes change pad state.
- [ ] **Step 4:** Run. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rs): controller playback semantics`.

### Task 12: Controller library, faders, banks, devices

**Files:**
- Modify: `src/controller.rs`
- Test: `tests/controller_library.rs`

**Interfaces:**
- Consumes: Task 11, `Library` (Task 5).
- Produces on `Controller`: `add_pad(&mut self, background: bool) -> usize` (appends an empty pad named `Pad <n>` to the active bank with the given background flag and returns its index), `remove_pad(&mut self, i: usize) -> Result<(), CtlError::LastPad>` (removes the pad, deletes its library copy if unreferenced, shifts later pads up, a bank keeps at least one pad; persists via `save_group`; tests `add_pad_appends_empty_pad_and_persists`, `remove_pad_shifts_later_pads_and_cleans_library`, `last_pad_cannot_be_removed`); `assign_file(&mut self, i: usize, src: &Path) -> Result<(), CtlError>` (validates mp3/wav/ogg/flac, imports to library, deletes the replaced library copy if unreferenced); `clear_pad(&mut self, i: usize)`; `rename_pad(&mut self, i: usize, name: String)`; `set_pad_looping`, `set_pad_background(&mut self, i: usize, on: bool)`, `set_pad_shortcut(&mut self, i: usize, key: Option<String>) -> Result<(), CtlError::ShortcutTaken>` (unique within the current bank), `set_pad_midi(&mut self, i: usize, id: Option<i64>)`, `set_pad_output(&mut self, i: usize, device: Option<String>, channels: Option<Vec<u32>>)`, `set_pad_filter(&mut self, i: usize, t: FilterType, hz: f64)`; `add_fader(&mut self, name: String) -> String`, `rename_fader`, `delete_fader(&mut self, id: &str)` (unlinks, pads keep volume), `assign_pad_fader(&mut self, i: usize, fader: Option<String>)` (pad volume takes the fader's), `update_fader_volume(&mut self, idx: usize, v: f64)` (overwrites linked pads across all banks, persists, applies live), `set_fader_midi`; `add_bank(&mut self, name: String)`, `rename_bank`, `delete_bank(&mut self, i: usize) -> Result<(), CtlError::LastBank>`; `select_global_device(&mut self, name: Option<String>)` (400 ms debounce through `tick`, restarts followers carrying volume, loop, routing, background and resuming from cursor); `set_pad_device_debounced` (300 ms, resets channels); `sanitize_current_bank(&mut self)` (relocate by basename in the library, clear if missing, copy in if outside); `predecode_current_bank(&mut self)`.

- [ ] **Step 1: Write failing tests:** `assign_rejects_unsupported_extension`; `assign_replaces_and_deletes_old_library_copy_only_if_unreferenced`; `clear_pad_removes_library_copy_when_last_reference`; `shortcut_unique_per_bank_only`; `fader_move_overwrites_linked_pads_in_all_banks_and_persists`; `delete_fader_unlinks_but_keeps_volume`; `assign_to_fader_takes_fader_volume`; `last_bank_cannot_be_deleted`; `delete_bank_removes_its_library_copies`; `global_device_change_debounced_400ms_and_carries_volume_loop_routing_background`; `per_pad_device_change_debounced_300ms_resets_channels`; `upgraded_pads_with_reset_devices_emit_one_notice` (from `OpenReport.reset_pad_devices`); `sanitize_relocates_missing_by_basename_or_clears`; `predecode_warms_cache_for_current_bank_only`; `unicode_and_space_paths_assign_and_play` (Review Focus 1).
- [ ] **Step 2:** Run `cargo test --test controller_library`. Expected: FAIL.
- [ ] **Step 3:** Implement. Every mutation saves through `Storage` (Task 4) and emits `state`.
- [ ] **Step 4:** Run. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rs): controller library, faders, banks and devices`.

### Task 13: Master timer

**Files:**
- Create: `src/timer.rs`
- Modify: `src/controller.rs` (publish `remaining` in `TransportSnapshot`)
- Test: `tests/timer.rs`

**Interfaces:**
- Produces: `fn remaining_seconds(voices: &[TimerVoice]) -> f64` where `struct TimerVoice { duration_s: f64, position_s: f64, looping: bool, background: bool }`; `fn format_mmss(seconds: f64) -> String` (rounded `MM:SS`); `fn completion_iso(now_local: DateTime<Local>, remaining: f64) -> String` (local ISO 8601 without `Z`); `fn urgency(remaining: f64) -> Urgency` (`Normal` over 30 s, `Warn` 30 s or less, `Critical` 10 s or less, `Blink` 5 s or less).

- [ ] **Step 1: Write failing tests:** `max_over_active_non_background_voices`; `looping_voice_uses_duration_minus_position_mod_duration`; `background_voices_ignored`; `format_rounds` (`59.6` → `01:00`, `0.0` → `00:00`, `3599.5` → `60:00`); `completion_has_no_z_suffix`; `urgency_thresholds_at_exact_boundaries` (30.0, 10.0, 5.0).
- [ ] **Step 2:** Run `cargo test --test timer`. Expected: FAIL.
- [ ] **Step 3:** Implement and wire into `transport_snapshot` (remaining, formatted string, completion).
- [ ] **Step 4:** Run. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rs): master timer`.

### Task 14: MIDI

**Files:**
- Create: `src/midi.rs`
- Modify: `src/controller.rs`
- Test: `tests/midi.rs`

**Interfaces:**
- Consumes: `trigger_id` (Task 2), `Controller` (Tasks 11–12).
- Produces: `struct MidiMessage { kind: MidiMsgKind, channel: u8, number: u8, value: u8 }` with `MidiMsgKind { NoteOn, NoteOff, ControlChange, ProgramChange, PolyAftertouch, ChannelAftertouch, PitchBend }`; `fn parse(bytes: &[u8]) -> Option<MidiMessage>` (note-on with velocity 0 becomes `NoteOff`; SysEx and clock return `None`); `trait MidiPorts { fn list(&self) -> Vec<String>; fn connect(&self, name: &str, tx: Sender<MidiMessage>) -> Result<Box<dyn MidiConnection>>; }`; `struct MidiManager` with `MidiManager::new(ports: Arc<dyn MidiPorts>)`, `poll(&mut self) -> Vec<String>` (called every 2 s; reconnects the remembered `midiDeviceName` when it reappears), `connect(&mut self, name: &str)`, `disconnect(&mut self)` (really closes the port), `devices(&self) -> Vec<MidiDeviceInfo { name, connected }>`; `Controller::on_midi(&mut self, m: MidiMessage)`, `Controller::start_learn(&mut self, target: LearnTarget)` and `cancel_learn`, with `enum LearnTarget { Pad(usize), Fader(usize) }`.

- [ ] **Step 1: Write failing tests:** `parse_note_cc_pc_and_aftertouch_pitchbend`; `note_on_velocity_zero_is_note_off`; `sysex_and_clock_ignored`; `note_on_triggers_first_matching_pad_in_current_bank_only`; `program_change_triggers_pad`; `cc_matching_pad_with_value_gt_0_triggers_and_consumes`; `cc_matching_pad_with_value_0_consumes_without_triggering` (never reaches faders); `cc_otherwise_sets_every_matching_fader_to_value_over_127`; `note_off_ignored`; `learn_pad_takes_first_note_on_or_cc_value_gt_0`; `learn_fader_takes_first_cc_any_value`; `learn_cancel_and_reassign_and_remove`; `learn_requires_connected_device`; `poll_adds_and_removes_devices_without_refresh_button`; `remembered_device_reconnects_when_it_reappears`; `disconnect_closes_port` (fake port records `close`); `device_name_with_unicode_and_spaces_connects`.
- [ ] **Step 2:** Run `cargo test --test midi`. Expected: FAIL.
- [ ] **Step 3:** Implement with midir (`MidirPorts`) behind the `MidiPorts` trait; the callback only parses and sends on a channel; the controller drains the channel on its tick.
- [ ] **Step 4:** Run. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rs): midi input, dispatch and learn`.

### Task 15: HTTP API

**Files:**
- Create: `src/api/mod.rs`, `src/api/state_json.rs`
- Test: `tests/api.rs` (uses `axum` in-process with `tower::ServiceExt::oneshot`, a controller on `NullSinkFactory`)

**Interfaces:**
- Consumes: `Controller` behind `Arc<Mutex<Controller>>` (`type SharedController`), `MidiManager`.
- Produces: `fn router(state: ApiState) -> axum::Router` with every endpoint in the spec's table; `fn build_state_json(c: &Controller, now: DateTime<Local>) -> serde_json::Value`; `struct ApiState { controller: SharedController, midi: Arc<Mutex<MidiManager>>, diagnostics: Arc<Diagnostics> }`.

- [ ] **Step 1: Write failing tests:** `state_shape_matches_spec` (golden JSON with `global` keys incl. `midi_device`, `pads[]` skipping background pads, `playback.state` in `empty|stopped|playing|paused`); `paused_pad_reports_paused`; `duration_seconds_filled_from_decoded_file`; `every_endpoint_returns_OK_text_on_success_and_cors_star`; `options_preflight_answered`; `bad_indexes_return_400_Invalid_index` for `/play/99`, `/play/-1`, `/play/abc`, `/play/99999999999999999999`, `/groups/9/switch`, `/volume/fader/9/0.5` (Review Focus 3); `volumes_and_seek_clamp_0_to_1_and_nan_is_400` (`NaN`, `inf`, `-0.5`, `1e309`); `audio_devices_is_default_is_system_default_not_selected`; `midi_connect_with_long_or_unicode_name_returns_404_not_panic` (4 KB name); `play_toggles_pause_resume`; `switch_group_stops_audio`; `levels_and_timer_shapes`.
- [ ] **Step 2:** Run `cargo test --test api`. Expected: FAIL.
- [ ] **Step 3:** Implement. Handlers lock the controller briefly and never hold the lock across `.await`. Index parsing uses `i64` then range-checks.
- [ ] **Step 4:** Run. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rs): local HTTP API`.

### Task 16: Timer socket, overlay page, webhook, diagnostics

**Files:**
- Create: `src/api/timer_ws.rs`, `src/api/overlay.rs`, `src/api/webhook.rs`, `src/api/diagnostics.rs`
- Test: `tests/api_extras.rs`

**Interfaces:**
- Produces: `async fn serve_timer_ws(addr: SocketAddr, timer: watch::Receiver<TimerSnapshot>) -> Result<(), BindError>` (pushes `{remaining_seconds, formatted}` every 500 ms to all clients); `fn overlay_html() -> &'static str` (served at `/overlay/timer`; reads query params `size`, `color`, `bg`, `host`, `port`; reconnect 1.5 s ×1.5 up to 15 s); `async fn run_webhook(url: watch::Receiver<String>, interval: watch::Receiver<u64>, state: ApiState)`; `fn valid_webhook_url(s: &str) -> bool`; `struct Diagnostics` with `api_status(&self) -> PortStatus { Running, Unavailable(String) }` for each port.

- [ ] **Step 1: Write failing tests:** `ws_clients_receive_json_every_500ms` (paused clock); `overlay_page_contains_ws_url_logic_and_params`; `webhook_posts_state_json_with_content_type_and_2s_timeout` (local test server); `webhook_errors_swallowed_and_no_retry`; `empty_url_disables_webhook`; `url_validation` (`http://a`, `https://a/b` ok; `ftp://a`, `http://`, `` rejected); `interval_change_restarts_timer`; `port_in_use_sets_unavailable_status_and_app_keeps_running` (bind a listener on a random port first, Review Focus 3).
- [ ] **Step 2:** Run `cargo test --test api_extras`. Expected: FAIL.
- [ ] **Step 3:** Implement with tokio-tungstenite and reqwest (rustls). Servers bind `0.0.0.0` on 9696 and 9697 in production, with ports injectable for tests.
- [ ] **Step 4:** Run. Expected: PASS.
- [ ] **Step 5: Commit** `feat(rs): timer socket, overlay, webhook and diagnostics`.

### Task 17: Tauri shell: commands, events, windows, platform behavior

**Files:**
- Create: `src/commands.rs`, `src/events.rs`, `src/app.rs`, `src/signals.rs`, `src/timer_window.rs`
- Modify: `src/lib.rs`, `src/main.rs`, `tauri.conf.json`, `capabilities/default.json`
- Test: `tests/events_coalescing.rs`

**Interfaces:**
- Consumes: everything above.
- Produces: Tauri commands mirroring `Controller` (`add_pad(background)`, `remove_pad(i)`, `play_pad(i)`, `stop_pad(i)`, `stop_all()`, `seek_pad(i, fraction)`, `skip_pad(i, seconds)`, `restart_pad(i)`, `switch_tab(i)`, `assign_file(i, path)`, `clear_pad(i)`, `rename_pad(i, name)`, `update_pad_volume`, `update_fader_volume`, `update_master_volume`, `set_pad_*`, `add_fader`, `delete_fader`, `assign_pad_fader`, `add_bank`, `rename_bank`, `delete_bank`, `select_audio_device(name)`, `refresh_audio_devices()`, `midi_connect(name)`, `midi_disconnect()`, `start_learn(target)`, `cancel_learn()`, `set_setting(key, value)`, `get_waveform(path) -> Vec<f32>`, `open_timer_window()`, `restart_engine()`, `get_state() -> StateSnapshot`); events `state` (full snapshot after any change), `transport` (20 Hz while anything plays), `levels` (30 Hz, latest value only), `notice` (string), `engine_status`, `midi_learned`; `struct Coalescer<T>` (keeps only the newest value per tick).

- [ ] **Step 1: Write failing test** `slow_consumer_drops_old_levels_not_new` (push 1000 levels while the consumer sleeps; assert only the newest is delivered and the producer never blocks).
- [ ] **Step 2:** Run `cargo test --test events_coalescing`. Expected: FAIL; implement `Coalescer` and pass.
- [ ] **Step 3:** Wire the app in `app.rs`: register `single-instance` first (second launch shows and focuses the window then exits 0), `window-state`, `dialog`; open storage (show `StorageError::NewerVersion` as a blocking error screen payload, not a panic), start the engine, controller, MIDI poll (2 s), the tokio runtime with both servers, webhook, and the 100 ms controller tick; startup device restore (10 tries at 500 ms). Forward Tauri's native file-drop event to the frontend with pointer position. `timer_window.rs` opens the borderless, resizable (min 200×56), always-on-top window labelled `timer`, remembered via window-state. `signals.rs` handles SIGTERM, SIGINT, SIGHUP on macOS and Linux (log, close streams, exit 0). Write the logging heartbeat (memory, engine state, API counts).
- [ ] **Step 4:** Run `cargo build` and `cargo test`. Expected: PASS. Then run `cargo tauri dev` and confirm the window opens, `curl http://localhost:9696/state` returns JSON, and a second `cargo tauri dev` instance focuses the first and exits.
- [ ] **Step 5: Commit** `feat(rs): Tauri shell, commands, events and windows`.

### Task 18: UI foundation (theme, fonts, API client, stores, ballistics)

**Files:**
- Create: `ui/src/lib/theme.css`, `ui/src/lib/fonts.css`, `ui/public/fonts/*` (Inter, JetBrains Mono, Noto Sans Malayalam, Noto Sans Devanagari, Noto Sans Arabic, Noto Color Emoji, subset woff2), `ui/src/lib/api.ts`, `ui/src/lib/types.ts`, `ui/src/lib/stores.ts`, `ui/src/lib/ballistics.ts`, `ui/src/lib/format.ts`
- Test: `ui/src/lib/ballistics.test.ts`, `ui/src/lib/format.test.ts`

**Interfaces:**
- Produces: `types.ts` mirroring `StateSnapshot`, `TransportSnapshot`, `LevelsSnapshot`; `api.ts` one typed async function per Tauri command (names match Task 17); `stores.ts` Svelte stores `state`, `transport`, `levels`, `notices`, `engineStatus` fed by `listen('state'|'transport'|'levels'|'notice'|...)`; `ballistics.ts`: `class MeterBallistics { update(peak: number): { value: number; hold: number }; }`; `format.ts`: `formatTime(seconds: number): string` (`m:ss`), `formatRemaining(seconds: number): string` (`MM:SS`), `gridColumns(width: number, preferred: number): number`; `waveforms.ts`: `class WaveformCache { get(path: string): Promise<number[] | null>; }` (caches per path, 12 s timeout per request, retry delay `1 << (failures - 1)` seconds, 30 s from the fifth failure).

- [ ] **Step 1: Write failing tests:** ballistics: `rise_is_instant`; `decay_is_0_85_per_tick`; `values_under_0_001_clamp_to_0`; `hold_follows_value_then_after_60_ticks_decays_0_95`; `hold_marker_visible_only_when_peak_gt_0_01`. format: `time_formats` (`0` → `0:00`, `65` → `1:05`), `remaining_rounds`, `grid_columns_clamps_between_2_and_preferred` (`floor((w+10)/(176+10))`). waveforms: `caches_per_path`, `times_out_at_12s`, `backoff_is_1_2_4_8_then_30s_from_fifth_failure` (fake timers).
- [ ] **Step 2:** Run `npm test` in `padvibe-rs/ui`. Expected: FAIL.
- [ ] **Step 3:** Implement. `theme.css` defines CSS variables for dark and light exactly as in the spec's Theme bullet, following `prefers-color-scheme` when the setting is System. `fonts.css` declares local `@font-face` with `unicode-range` per script and the stack `Inter, 'Noto Sans Malayalam', 'Noto Sans Devanagari', 'Noto Sans Arabic', system-ui, sans-serif`.
- [ ] **Step 4:** Run `npm test`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): theme, fonts, api client, stores and meter ballistics`.

### Task 19: Home screen UI

**Files:**
- Create: `ui/src/components/{TopBar,BankTabs,PadGrid,PadTile,WaveformCanvas,Mixer,ChannelStrip,LevelMeter,BottomBar,ContextMenu,Toasts}.svelte`; `ui/src/lib/keyboard.ts`
- Modify: `ui/src/App.svelte`
- Test: `ui/src/components/PadTile.test.ts`, `ui/src/lib/keyboard.test.ts`

**Interfaces:**
- Consumes: Task 18 stores and `api.ts`.
- Produces: components implementing the spec's Home and Pad tile bullets and the canvas at the reference URL. `keyboard.ts`: `handleKey(e: KeyboardEvent, ctx: { editing: boolean; pads: PadView[] }): KeyAction | null` where `KeyAction` is `{type:'play',i}|{type:'stop',i}|{type:'stopAll'}`.

- [ ] **Step 1: Write failing tests:** `tile_renders_empty_stopped_starting_playing_states` (class and text for `+ Assign sample`, play glyph, playing green); `tile_name_uses_dir_auto_and_truncates`; `tile_click_calls_play_pad_and_right_click_opens_menu`; `tile_hover_reveals_seek_and_skip_buttons`; `inline_rename_enter_saves_empty_cancels`; `space_stops_all`, `key_plays`, `shift_key_stops`, `keys_ignored_while_editing_a_name`, `keys_match_current_bank_only`; `grid_splits_foreground_and_background_sections`; `meter_bar_uses_ballistics_in_raf` (fake timers).
- [ ] **Step 2:** Run `npm test`. Expected: FAIL.
- [ ] **Step 3:** Implement the components to match the reference canvas (52 px top bar, 5-column grid, 320 px mixer panel, 52 px bottom bar, below 900 px chips collapse and the mixer becomes a drawer). Waveform and meters draw on `<canvas>` only when values change; no CSS filters or large shadows over canvases.
- [ ] **Step 4:** Run `npm test`, then `cargo tauri dev` and compare the window against the canvas screenshot for the dark theme. Expected: tests PASS; layout matches.
- [ ] **Step 5: Commit** `feat(ui): home screen, pad tiles, mixer and bars`.

### Task 20: Dialogs (pad settings, fader, bank, MIDI learn)

**Files:**
- Create: `ui/src/components/dialogs/{PadSettings,FaderDialog,PromptDialog,ConfirmDialog,MidiLearn}.svelte`
- Test: `ui/src/components/dialogs/PadSettings.test.ts`

**Interfaces:**
- Consumes: Task 18 api. Produces: dialogs matching the spec's Pad settings, Fader dialog and Tabs bullets.

- [ ] **Step 1: Write failing tests:** `playback_tab_volume_loop_background_fader_picker_and_new_fader`; `triggers_tab_key_capture_esc_cancels_and_ignores_modifiers`; `shortcut_taken_shows_inline_error`; `midi_learn_listens_and_assigns_then_stops_and_shows_connect_link_when_no_device`; `output_tab_channel_chips_only_when_device_has_more_than_2_channels_and_stereo_1_2_action`; `filter_control_sets_type_and_frequency`; `fader_dialog_learn_linked_chips_and_delete_confirm`; `bank_add_rename_delete_with_confirmation_and_last_bank_disabled`; `clear_pad_requires_confirmation`.
- [ ] **Step 2:** Run `npm test`. Expected: FAIL.
- [ ] **Step 3:** Implement (max width 560 for pad settings; focus trapped; Esc closes; all buttons real `<button>`).
- [ ] **Step 4:** Run `npm test`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): pad, fader, bank and learn dialogs`.

### Task 21: Settings, splash, diagnostics, timer window, drag-drop

**Files:**
- Create: `ui/src/components/settings/{SettingsDialog,General,Audio,Midi,Integrations,Diagnostics}.svelte`, `ui/src/components/Splash.svelte`, `ui/src/timer/TimerWindow.svelte`, `ui/src/lib/dragdrop.ts`
- Modify: `ui/src/main.ts` (route `?window=timer` to `TimerWindow`)
- Test: `ui/src/components/settings/Settings.test.ts`, `ui/src/timer/TimerWindow.test.ts`, `ui/src/lib/dragdrop.test.ts`

**Interfaces:**
- Produces: `dragdrop.ts`: `tileIndexAt(x: number, y: number, rects: DOMRect[]): number | null`; `validDropExtension(name: string): boolean`; Settings sections per the spec (General theme and columns; Audio device list, Refresh and buffer size; MIDI list, Connect, Disconnect, Refresh; Integrations IP, state URL, copy, webhook URL with validation and Save, OBS URL; Diagnostics status pills, last error, Restart engine, log path copy, "API unavailable: port in use" row).

- [ ] **Step 1: Write failing tests:** `settings_rail_has_5_sections_and_integrations_shows_ip_and_copy`; `webhook_url_validation_blocks_non_http`; `diagnostics_shows_port_in_use_row`; `startup_error_screen_for_newer_database_version`; `timer_window_shows_mmss_with_urgency_colors_and_blinks_in_last_5s` (alpha 1.0 and 0.45 at 400 ms); `timer_window_font_size_is_clamp_0_55h_28_220`; `drop_maps_pointer_to_tile_and_rejects_bad_extension_with_toast`; `splash_shows_error_box_when_engine_fails`.
- [ ] **Step 2:** Run `npm test`. Expected: FAIL.
- [ ] **Step 3:** Implement. The timer window listens to the same `transport` event and has a drag region over the card and a close X.
- [ ] **Step 4:** Run `npm test`. Expected: PASS. Then in `cargo tauri dev` open the timer window and confirm it stays above other apps.
- [ ] **Step 5: Commit** `feat(ui): settings, splash, timer window and drag-drop`.

### Task 22: Script rendering and layout tests

**Files:**
- Create: `ui/e2e/scripts.spec.ts`, `ui/e2e/fixtures/names.ts`, `ui/playwright.config.ts`

**Interfaces:**
- Consumes: the Vite dev build with a mocked Tauri API (`ui/e2e/mock-tauri.ts` supplying a `StateSnapshot` fixture).

- [ ] **Step 1: Write the failing e2e tests** with names `സ്വാഗതം`, `കൈയടി`, `तालियाँ`, `स्वागत संगीत`, `تصفيق`, `ضحك`, `🔔 Bell`, and a 60-character mixed name: `pad_names_do_not_clip_joined_glyphs` (rendered text height within bounds, `scrollWidth` truncation with ellipsis, no overflow on the tile); `arabic_names_align_rtl_via_dir_auto`; `tab_chips_and_fader_names_render_all_scripts`; `layout_at_1280_and_800_and_600_widths` (chips collapse, mixer drawer); `meter_canvas_repaints_only_on_change` (spy on `fillRect` count over 2 s of constant value).
- [ ] **Step 2:** Run `npx playwright test` in `padvibe-rs/ui` with the WebKit and Chromium projects. Expected: FAIL until fonts and styles are wired.
- [ ] **Step 3:** Fix any clipping (line-height, padding, font fallback order) found by the tests in the components from Tasks 19–21; do not loosen the assertions.
- [ ] **Step 4:** Run the e2e suite. Expected: PASS on both engines. Add the e2e run to the CI workflow for `ubuntu-22.04`.
- [ ] **Step 5: Commit** `test(ui): script rendering and layout e2e`.

### Task 23: Packaging and release

**Files:**
- Create: `padvibe-rs/src-tauri/entitlements.plist`, `padvibe-rs/src-tauri/Info.plist`, `.github/workflows/padvibe-rs-release.yml`
- Modify: `padvibe-rs/src-tauri/tauri.conf.json`, `README.md` (new architecture section replacing the sidecar description)

**Interfaces:**
- Produces: release artifacts `PadVibe-<version>-macos-arm64.dmg`, `PadVibe-<version>-macos-x86_64.dmg`, `PadVibe-<version>-windows-x64.zip`, `PadVibe-<version>-linux-x64.tar.gz` (plus AppImage).

- [ ] **Step 1:** `entitlements.plist`: audio input, network server and client, user-selected file read/write, hardened runtime, not sandboxed (drop the old JIT and library-validation entitlements; no sidecar remains). `Info.plist`: `NSMicrophoneUsageDescription`, `NSBluetoothAlwaysUsageDescription`, `LSMinimumSystemVersion` 10.15.
- [ ] **Step 2:** Release workflow matrix `macos-14` (target `aarch64-apple-darwin`), `macos-13` (`x86_64-apple-darwin`), `windows-latest`, `ubuntu-22.04`; macOS jobs sign and notarize with the entitlements applied at signing time, then run `codesign -d --entitlements :- PadVibe.app` and fail the job if the audio-input entitlement is missing (guards the old re-sign bug). Windows bundles the WebView2 bootstrapper. Linux produces tarball and AppImage. The Homebrew cask keeps its DMG naming; leave the cask file untouched and note the new asset names in the PR.
- [ ] **Step 3:** Run `cargo tauri build` on this machine. Expected: a `.app` and `.dmg` build, the app launches, `codesign -d --entitlements` shows the entitlements.
- [ ] **Step 4:** Update `README.md`: replace the Flutter and Python sidecar architecture with the Tauri architecture, the build commands, and the 1.10.2 to 2.0 upgrade note (per-pad device routing must be re-selected once).
- [ ] **Step 5: Commit** `build(rs): packaging, entitlements and release workflow`.

### Task 24: End-to-end parity checks against a real 1.10.2 profile

**Files:**
- Create: `padvibe-rs/src-tauri/tests/parity.rs`, `padvibe-rs/docs/manual-checklist.md`

**Interfaces:**
- Consumes: the whole core with `NullSinkFactory`.

- [ ] **Step 1: Write the failing parity tests** (using the fixture v1 DB from Task 3 copied to a temp dir): `upgrade_in_place_keeps_groups_faders_settings_and_library`; `second_open_after_migration_is_a_no_op`; `trigger_ids_from_old_db_still_fire_the_same_pads`; `api_state_for_upgraded_db_excludes_background_pads`; `rapid_trigger_stop_storm_through_the_api_and_midi_at_once_leaves_no_stuck_voices`; `engine_stall_does_not_block_api_state_requests` (a `FaultySinkFactory` that hangs; `/state` responds within 200 ms).
- [ ] **Step 2:** Run `cargo test --test parity`. Expected: FAIL for anything unwired; fix wiring, not the assertions.
- [ ] **Step 3:** Write `docs/manual-checklist.md` from the spec's Testing section: device hotplug, multi-channel routing, RODECaster Pro pads, Bluetooth MIDI on macOS, drag-and-drop, single-instance relaunch, WebKitGTK meter smoothness, always-on-top timer on Windows and macOS (and normal-window fallback on Wayland). Execute the items possible on this machine and record results in the file.
- [ ] **Step 4:** Run `cargo test` and `npm test`. Expected: all PASS.
- [ ] **Step 5: Commit** `test(rs): upgrade and parity checks, manual checklist`.

---

## Self-review notes

- **Spec coverage:** audio (Tasks 6–10), play semantics (11), library/faders/banks/devices (12), timer (13), MIDI (14), API and webhook (15–16), storage (3–5), UI (18–21), scripts (22), platform/packaging (17, 23), testing and upgrade (24). Single-instance, signals, window-state, logging heartbeat live in Tasks 1 and 17.
- **Known gaps that need an executor decision, not a plan decision:** exact ring buffer sizes, resampler quality, and the Windows/Linux app-support folder names (derived in Task 1 Step 3).
