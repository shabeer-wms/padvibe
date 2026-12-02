import type { PadView } from '../lib/types';

export const pad = (over: Partial<PadView> = {}): PadView => ({
  name: 'Applause', path: '/s/applause.mp3', color: 1, isLooping: false, keyboardShortcut: null,
  midiNote: null, volume: 1, isBackground: false, faderId: null, deviceName: null,
  outputChannels: null, filterType: 'none', filterFrequency: 20000,
  playMode: 'toggle', fadeInMs: 0, fadeOutMs: 0, chokeGroup: null, kind: 'sample', trimStart: 0, trimEnd: null, followNext: false, sendProgram: true, programVolume: 1, state: 'stopped',
  positionSeconds: 0, durationSeconds: 90, ...over,
});

export const emptyPad = (over: Partial<PadView> = {}): PadView =>
  pad({ name: '', path: null, state: 'empty', durationSeconds: 0, ...over });

/** Names in the scripts the UI must render: Latin, Malayalam, Hindi, Arabic, emoji. */
export const SCRIPT_NAMES = ['Sting 1', 'സ്വാഗതം', 'तालियाँ', 'ضحك', '🎺 Fanfare'];
