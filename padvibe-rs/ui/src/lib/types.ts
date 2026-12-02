// Contract with the Rust side: every struct is serialized with
// #[serde(rename_all = "camelCase")]. Keep this file authoritative.

export type PadState = 'empty' | 'stopped' | 'starting' | 'playing' | 'paused';
export type FilterType = 'none' | 'lowpass' | 'highpass';
export type PlayMode = 'toggle' | 'restart' | 'stop' | 'ignore' | 'hold';
export type PadKind = 'sample' | 'stopAll';

export interface PadView {
  name: string;
  path: string | null;
  color: number | null;
  isLooping: boolean;
  keyboardShortcut: string | null;
  midiNote: number | null;
  volume: number;
  isBackground: boolean;
  faderId: string | null;
  deviceName: string | null;
  outputChannels: number[] | null;
  filterType: FilterType;
  filterFrequency: number;
  playMode: PlayMode;
  fadeInMs: number;
  fadeOutMs: number;
  chokeGroup: number | null;
  kind: PadKind;
  trimStart: number;
  trimEnd: number | null;
  followNext: boolean;
  /** Feeds the Program (on-air) bus; default true. */
  sendProgram: boolean;
  /** Fader position 0..1 of the pad's Program send; default 1. */
  programVolume: number;
  state: PadState;
  positionSeconds: number;
  durationSeconds: number;
}

export interface BankView {
  id: string;
  name: string;
  pads: PadView[];
}

export interface FaderView {
  id: string;
  name: string;
  volume: number;
  midiCc: number | null;
}

export interface SettingsView {
  selectedAudioDeviceName: string | null;
  remoteEndpointUrl: string;
  webhookIntervalMs: number;
  gridColumns: number;
  themeMode: 'system' | 'light' | 'dark';
  midiDeviceName: string | null;
  bufferFrames: number;
  padRemaining: boolean;
  globalHotkeys: boolean;
  /** 'default' or a name from audioHosts. */
  audioHost: string;
  /** null: auto (each device's default). `engine.sampleRate` is the actual rate. */
  sampleRate: number | null;
  /** The main output's 0-based channel pair; null: the first channels. */
  mainChannels: [number, number] | null;
  /** No device: no booth. */
  booth: OutputView;
  /** One per possible deck (4); no device: the main output. */
  deckOutputs: OutputView[];
}

export interface OutputView {
  device: string | null;
  channels: [number, number] | null;
}

export interface AudioDeviceView {
  id: number;
  name: string;
  channels: number;
  isDefault: boolean;
  isSelected: boolean;
}

export interface MidiDeviceView {
  name: string;
  connected: boolean;
}

export type PortStatus = { kind: 'running' } | { kind: 'unavailable'; reason: string };

export interface EngineView {
  status: 'starting' | 'ready' | 'error';
  message: string | null;
  sampleRate: number | null;
  deviceName: string | null;
}

export interface StateSnapshot {
  banks: BankView[];
  activeBank: number;
  faders: FaderView[];
  settings: SettingsView;
  masterVolume: number;
  audioDevices: AudioDeviceView[];
  audioHosts: string[];
  midiDevices: MidiDeviceView[];
  engine: EngineView;
  http: PortStatus;
  timerSocket: PortStatus;
  localIp: string | null;
  logPath: string;
  learning: boolean;
  startupError: string | null;
  /** Optional until every core build sends them; the UI shows "Off air" and no decks without. */
  broadcast?: BroadcastView;
  decks?: DecksView;
}

export interface TransportPad {
  state: PadState;
  positionSeconds: number;
  durationSeconds: number;
}

/** `pads` is for the active bank only, index-aligned with `banks[activeBank].pads`. */
export interface TransportSnapshot {
  pads: TransportPad[];
  remainingSeconds: number;
  formattedRemaining: string;
  urgency: 'normal' | 'warn' | 'critical' | 'blink';
  activeVoices: number;
}

export interface LevelsSnapshot {
  peakL: number;
  peakR: number;
  rmsL: number;
  rmsR: number;
}

/** What MIDI Learn is waiting for; `id` is the pad index in the active bank or the fader index. */
export interface LearnTarget {
  target: 'pad' | 'fader';
  id: number;
}

/** Payload of the `midi_learned` event. */
export type MidiLearned = LearnTarget;

/** Payload of the `file_drop` event; x/y are the pointer position in CSS pixels. */
export interface FileDrop {
  paths: string[];
  x: number;
  y: number;
}

// ---- Broadcast and decks (spec 2026-12-02-broadcast-design.md, Shared contract) ----

export type StreamState = 'idle' | 'connecting' | 'live' | 'reconnecting';
export type StreamKind = 'libretimeMain' | 'libretimeShow' | 'icecast';
export type StreamFormat = 'mp3' | 'opus';
export interface StereoLevel {
  l: number;
  r: number;
}

export interface StreamProfileView {
  id: number;
  name: string;
  kind: StreamKind;
  host: string;
  port: number;
  mount: string;
  user: string;
  /** The password itself never leaves the core (it lives in the OS keychain). */
  hasPassword: boolean;
  tls: boolean;
  format: StreamFormat;
  bitrate: number;
  sampleRate: number;
  channels: 1 | 2;
  nameTag: string;
  description: string;
  genre: string;
  public: boolean;
}

export interface InputView {
  id: number;
  deviceName: string;
  /** 0-based device channels: one mono channel (`[c, null]`) or a stereo pair. */
  channels: [number, number | null];
  name: string;
  volume: number;
  mute: boolean;
  toProgram: boolean;
  monitor: boolean;
  talkover: boolean;
  level: StereoLevel;
  status: 'ok' | 'noSignal';
}

export interface BroadcastView {
  state: StreamState;
  profileId: number | null;
  error: string | null;
  elapsedS: number;
  listeners: number | null;
  title: string;
  programVolume: number;
  duckDb: number;
  programPeak: StereoLevel;
  profiles: StreamProfileView[];
  inputs: InputView[];
  cueDevice: string | null;
  cueChannels: [number, number] | null;
  autoConnect: boolean;
  /** Measured send rate, 5 s moving average; 0 while not live. */
  kbps?: number;
  /** Since go-live, like `overruns` and `reconnects`. */
  bytesSent?: number;
  overruns?: number;
  reconnects?: number;
  /** When the current connection went live (ms since the Unix epoch). */
  connectedAtMs?: number | null;
  /** Program ring fill at the latest stats (once a second). */
  bufferMs?: number;
  /** The last 200 entries, oldest first. */
  log?: BroadcastLogEntry[];
  /** Recording the Program mix to a file, live or not. */
  record?: RecordView;
}

export interface RecordView {
  recording: boolean;
  /** Seconds of audio written by this (or the last) recording. */
  elapsedS: number;
  /** The file being written, or the last one. */
  file: string | null;
  error: string | null;
  /** The folder the next recording goes to. */
  dir: string;
  format: 'mp3' | 'wav';
  /** MP3 only, kbps. */
  bitrate: number;
}

export interface BroadcastLogEntry {
  /** ms since the Unix epoch */
  t: number;
  level: 'info' | 'warn' | 'error';
  msg: string;
}

export interface DeckView {
  index: number;
  path: string | null;
  title: string;
  positionS: number;
  durationS: number;
  playing: boolean;
  volume: number;
  toProgram: boolean;
  toCue: boolean;
  cueS: number | null;
  level: StereoLevel;
  playlistId: number | null;
}

export interface PlaylistItemView {
  id: number;
  path: string;
  title: string;
}

export interface PlaylistView {
  id: number;
  name: string;
  items: PlaylistItemView[];
}

export interface DecksView {
  count: number;
  /** 0 = only deck 1, 0.5 = both, 1 = only deck 2. */
  crossfader: number;
  decks: DeckView[];
  playlists: PlaylistView[];
  /** PROPOSED (not in the shared contract yet): set with the `deckAutoNext` setting. */
  autoNext?: boolean;
  /** PROPOSED (not in the shared contract yet): crossfade length in ms, `deckFadeMs` setting. */
  fadeMs?: number;
}

/** `list_input_devices` result. */
export interface InputDeviceView {
  name: string;
  channels: number;
}

/** What `stream_profile_save` / `stream_profile_test` take: the view without the derived `hasPassword`; `id` null creates. */
export type StreamProfileInput = Omit<StreamProfileView, 'id' | 'hasPassword'> & { id: number | null };

/** What `set_input` takes: the view without the live fields and the volume (`set_input_volume`); `id` null creates. */
export type InputConfig = Omit<InputView, 'id' | 'volume' | 'level' | 'status'> & { id: number | null };
