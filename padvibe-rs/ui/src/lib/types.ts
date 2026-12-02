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
  midiDevices: MidiDeviceView[];
  engine: EngineView;
  http: PortStatus;
  timerSocket: PortStatus;
  localIp: string | null;
  logPath: string;
  learning: boolean;
  startupError: string | null;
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
