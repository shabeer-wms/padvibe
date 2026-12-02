// One typed wrapper per Tauri command. Arguments are camelCase (Tauri maps them
// to the snake_case Rust parameters). `i` is a pad index in the active bank.
import { invoke } from '@tauri-apps/api/core';
import type {
  FilterType, InputConfig, InputDeviceView, LearnTarget, PadKind, PlayMode, StateSnapshot, StreamProfileInput,
} from './types';

export const getState = () => invoke<StateSnapshot>('get_state');

// Transport and pads
export const playPad = (i: number) => invoke<void>('play_pad', { i });
export const stopPad = (i: number) => invoke<void>('stop_pad', { i });
export const stopAll = () => invoke<void>('stop_all');
export const seekPad = (i: number, fraction: number) => invoke<void>('seek_pad', { i, fraction });
export const skipPad = (i: number, seconds: number) => invoke<void>('skip_pad', { i, seconds });
export const restartPad = (i: number) => invoke<void>('restart_pad', { i });
export const assignFile = (i: number, path: string) => invoke<void>('assign_file', { i, path });
export const clearPad = (i: number) => invoke<void>('clear_pad', { i });
export const renamePad = (i: number, name: string) => invoke<void>('rename_pad', { i, name });
/** Appends an empty pad (flagged background or not) to the active bank; the new state arrives through the `state` event. */
export const addPad = (background: boolean) => invoke<void>('add_pad', { background });
/** Rejects for the last remaining pad of the bank. Deletes the sample from the library if no other pad uses it. */
export const removePad = (i: number) => invoke<void>('remove_pad', { i });

/** Esc: the first press fades every voice out over 800 ms, a second within 2 s stops at once. */
export const panicStop = () => invoke<void>('panic_stop');
/** Key-up / pointer-up of a pad: stops a `hold` pad, a no-op for every other mode. */
export const triggerRelease = (i: number) => invoke<void>('trigger_release', { i });
/**
 * Shift+click / Shift+key: restart the pad from its trim start whatever its play mode.
 * STUB: the shell does not expose this command yet (controller: `restart_pad_forced`).
 */
export const triggerPadRestart = (i: number) => invoke<void>('trigger_pad_restart', { i });
/** Within the active bank; `move` into an occupied pad swaps. */
export const movePad = (from: number, to: number, mode: 'move' | 'swap' | 'copy') =>
  invoke<void>('move_pad', { from, to, mode });

// Pad settings
export const setPadPlayMode = (i: number, mode: PlayMode) => invoke<void>('set_pad_play_mode', { i, mode });
/** Both 0..10000 ms. */
export const setPadFades = (i: number, fadeInMs: number, fadeOutMs: number) =>
  invoke<void>('set_pad_fades', { i, fadeInMs, fadeOutMs });
/** `group` 1..8, null for none. */
export const setPadChoke = (i: number, group: number | null) => invoke<void>('set_pad_choke', { i, group });
export const setPadKind = (i: number, kind: PadKind) => invoke<void>('set_pad_kind', { i, kind });
/** Absolute file seconds; `end` null plays to the end of the file. */
export const setPadTrim = (i: number, start: number, end: number | null) =>
  invoke<void>('set_pad_trim', { i, start, end });
/** Analyzes the file (up to 10 s) and stores and returns the detected region (absolute seconds). */
export const detectPadTrim = (i: number) =>
  invoke<{ start: number; end: number | null }>('detect_pad_trim', { i });
export const setPadFollow = (i: number, on: boolean) => invoke<void>('set_pad_follow', { i, on });
/** ARGB (0xAARRGGBB); null stores the default colour. */
export const setPadColor = (i: number, color: number | null) => invoke<void>('set_pad_color', { i, color });
export const setPadLooping = (i: number, on: boolean) => invoke<void>('set_pad_looping', { i, on });
export const setPadBackground = (i: number, on: boolean) =>
  invoke<void>('set_pad_background', { i, on });
/** Rejects when the key is already used by another pad in the current bank. */
export const setPadShortcut = (i: number, key: string | null) =>
  invoke<void>('set_pad_shortcut', { i, key });
/** `id` is a MIDI Trigger ID (see the spec's encoding), null clears it. */
export const setPadMidi = (i: number, id: number | null) => invoke<void>('set_pad_midi', { i, id });
/** `device` null follows the global device; `channels` null means stereo 1+2. */
export const setPadOutput = (i: number, device: string | null, channels: number[] | null) =>
  invoke<void>('set_pad_output', { i, device, channels });
export const setPadFilter = (i: number, filterType: FilterType, hz: number) =>
  invoke<void>('set_pad_filter', { i, filterType, hz });
export const assignPadFader = (i: number, fader: string | null) =>
  invoke<void>('assign_pad_fader', { i, fader });
/** The pad's send to the Program (on-air) bus; `volume` is a fader position 0..1. */
export const setPadProgram = (i: number, on: boolean, volume: number) =>
  invoke<void>('set_pad_program', { i, on, volume });

// Volumes (0..1). `idx` is the fader's index in `faders`.
export const updatePadVolume = (i: number, volume: number) =>
  invoke<void>('update_pad_volume', { i, volume });
export const updateFaderVolume = (idx: number, volume: number) =>
  invoke<void>('update_fader_volume', { idx, volume });
export const updateMasterVolume = (volume: number) =>
  invoke<void>('update_master_volume', { volume });

// Faders: `id` is the fader id from `FaderView`.
/** Resolves with the new fader's id. */
export const addFader = (name: string) => invoke<string>('add_fader', { name });
export const renameFader = (id: string, name: string) => invoke<void>('rename_fader', { id, name });
export const deleteFader = (id: string) => invoke<void>('delete_fader', { id });
export const setFaderMidi = (id: string, cc: number | null) =>
  invoke<void>('set_fader_midi', { id, cc });

// Banks (tabs). Switching stops all audio.
export const switchTab = (i: number) => invoke<void>('switch_tab', { i });
export const addBank = (name: string) => invoke<void>('add_bank', { name });
export const renameBank = (i: number, name: string) => invoke<void>('rename_bank', { i, name });
/** Rejects for the last remaining bank. */
export const deleteBank = (i: number) => invoke<void>('delete_bank', { i });
/** Resolve false at the last / first bank (no wrap). */
export const nextBank = () => invoke<boolean>('next_bank');
export const prevBank = () => invoke<boolean>('prev_bank');

// Devices and MIDI
export const selectAudioDevice = (name: string | null) =>
  invoke<void>('select_audio_device', { name });
export const refreshAudioDevices = () => invoke<void>('refresh_audio_devices');
export const refreshMidiDevices = () => invoke<void>('refresh_midi_devices');
export const midiConnect = (name: string) => invoke<void>('midi_connect', { name });
export const midiDisconnect = () => invoke<void>('midi_disconnect');
export const startLearn = (target: LearnTarget) => invoke<void>('start_learn', { target });
export const cancelLearn = () => invoke<void>('cancel_learn');

// App
/** Settings are stored as strings; non-strings are stringified here. */
export const setSetting = (key: string, value: string | number | boolean) =>
  invoke<void>('set_setting', { key, value: String(value) });
/** Peaks normalized to 0..1. */
export const getWaveform = (path: string) => invoke<number[]>('get_waveform', { path });
export const openTimerWindow = () => invoke<void>('open_timer_window');
export const restartEngine = () => invoke<void>('restart_engine');
/** Opens (or focuses) a second webview window: `index.html?window=<name>`. */
export const openWindow = (name: 'broadcast' | 'decks') => invoke<void>('open_window', { name });

// Broadcast. Volumes are fader positions 0..1.
export const listInputDevices = () => invoke<InputDeviceView[]>('list_input_devices');
/** Creates (`id` null) or replaces an input; resolves with its id. */
export const setInput = (input: InputConfig) => invoke<number>('set_input', { input });
export const removeInput = (id: number) => invoke<void>('remove_input', { id });
export const setInputVolume = (id: number, v: number) => invoke<void>('set_input_volume', { id, v });
export const setProgramVolume = (v: number) => invoke<void>('set_program_volume', { v });
/** `password` null keeps the stored one; resolves with the profile id. */
export const streamProfileSave = (profile: StreamProfileInput, password: string | null) =>
  invoke<number>('stream_profile_save', { profile, password });
export const streamProfileDelete = (id: number) => invoke<void>('stream_profile_delete', { id });
/** Connects once and disconnects; resolves with a status line (server name), rejects with the reason. */
export const streamProfileTest = (profile: StreamProfileInput, password: string | null) =>
  invoke<string>('stream_profile_test', { profile, password });
export const streamGoLive = (id: number) => invoke<void>('stream_go_live', { id });
export const streamStop = () => invoke<void>('stream_stop');
export const recordStart = () => invoke<void>('record_start');
export const recordStop = () => invoke<void>('record_stop');
/** Manual now-playing title; an empty string goes back to the automatic title. */
export const streamSetTitle = (text: string) => invoke<void>('stream_set_title', { text });
export const broadcastLogClear = () => invoke<void>('broadcast_log_clear');

// Decks: `deck` is the deck index (0-based).
export const deckLoad = (deck: number, path: string) => invoke<void>('deck_load', { deck, path });
export const deckPlay = (deck: number) => invoke<void>('deck_play', { deck });
export const deckPause = (deck: number) => invoke<void>('deck_pause', { deck });
/** Playing: back to the cue point and pause. Paused: set the cue point here. */
export const deckCue = (deck: number) => invoke<void>('deck_cue', { deck });
export const deckSeek = (deck: number, seconds: number) => invoke<void>('deck_seek', { deck, seconds });
export const deckVolume = (deck: number, v: number) => invoke<void>('deck_volume', { deck, v });
export const deckRouting = (deck: number, toProgram: boolean, toCue: boolean) =>
  invoke<void>('deck_routing', { deck, toProgram, toCue });
export const deckCrossfader = (v: number) => invoke<void>('deck_crossfader', { v });
export const deckSetPlaylist = (deck: number, playlistId: number | null) =>
  invoke<void>('deck_set_playlist', { deck, playlistId });

// Playlists
/** Resolves with the new playlist's id. */
export const playlistCreate = (name: string) => invoke<number>('playlist_create', { name });
export const playlistAdd = (id: number, paths: string[]) => invoke<void>('playlist_add', { id, paths });
export const playlistRemove = (id: number, itemId: number) => invoke<void>('playlist_remove', { id, itemId });
/** Moves the item at `from` to `to` (indices in the list). */
export const playlistMove = (id: number, from: number, to: number) =>
  invoke<void>('playlist_move', { id, from, to });
