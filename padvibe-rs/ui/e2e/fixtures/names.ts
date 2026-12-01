// Sample names in every script the UI must render: Latin, Malayalam, Devanagari (Hindi),
// Arabic (joined letters, right to left) and emoji. Fed to the demo backend as a snapshot.
import type { BankView, FaderView, PadView, StateSnapshot } from '../../src/lib/types';

export const LATIN = 'Applause';
export const MALAYALAM = ['സ്വാഗതം', 'കൈയടി'];
export const DEVANAGARI = ['तालियाँ', 'स्वागत संगीत'];
export const ARABIC = ['تصفيق', 'ضحك'];
export const EMOJI = '🔔 Bell';
/** 60 code points, Latin first so the whole string lays out left to right. */
export const LONG_MIXED = 'Applause സ്വാഗതം കൈയടി तालियाँ स्वागत संगीत تصفيق ضحك 🔔 Bell';
/** Long enough to truncate; Arabic first so it lays out right to left and truncates on the left. */
export const LONG_ARABIC = 'تصفيق ضحك تصفيق ضحك تصفيق ضحك تصفيق ضحك تصفيق ضحك';

/** Pad slot -> name; slots 0-9 are foreground, 10-11 background. */
export const PAD_NAMES = [
  LATIN, MALAYALAM[0], MALAYALAM[1], DEVANAGARI[0], DEVANAGARI[1],
  ARABIC[0], ARABIC[1], EMOJI, LONG_MIXED, LONG_ARABIC, ARABIC[0], MALAYALAM[1],
];
export const BACKGROUND_FROM = 10;
export const TAB_NAMES = ['Main', MALAYALAM[0], DEVANAGARI[0], ARABIC[0], EMOJI, LONG_MIXED];
export const FADER_NAMES = [MALAYALAM[0], DEVANAGARI[0], ARABIC[0], EMOJI, LONG_MIXED];

const pad = (name: string, i: number): PadView => ({
  name, path: `/samples/${name}.wav`, color: i, isLooping: false, keyboardShortcut: 'qwertyuiopas'[i] ?? null,
  midiNote: null, volume: 1, isBackground: i >= BACKGROUND_FROM, faderId: 'f0', deviceName: null,
  outputChannels: null, filterType: 'none', filterFrequency: 20000, state: 'stopped',
  positionSeconds: 0, durationSeconds: 12 + i,
});

const banks: BankView[] = TAB_NAMES.map((name, i) => ({
  id: `b${i}`, name, pads: i === 0 ? PAD_NAMES.map(pad) : [],
}));

const faders: FaderView[] = FADER_NAMES.map((name, i) => ({ id: `f${i}`, name, volume: 0.7, midiCc: 7 + i }));

/** What `window.__padvibeDemo.setState` takes (see src/dev/demoBackend.ts). */
export const scriptsFixture: Partial<StateSnapshot> = { banks, activeBank: 0, faders };
