import { keyOf } from './keyboard';

/** Display name of a MIDI Trigger ID (see the spec's encoding); '' when unset. */
export function midiTriggerName(id: number | null): string {
  if (id == null) return '';
  const part = (base: number, label: string) =>
    `${label} ${(id - base) % 200} (Ch ${Math.floor((id - base) / 200) + 1})`;
  if (id >= 50000) return part(50000, 'PC');
  if (id >= 30000) return part(30000, 'CC');
  if (id >= 10000) return part(10000, 'Note');
  return `ID ${id}`;
}

// The filter slider is logarithmic over 20 Hz..20 kHz, in 1000 steps.
const HZ_MIN = 20;
const HZ_MAX = 20000;
const STEPS = 1000;
export const posToHz = (pos: number) => Math.round(HZ_MIN * (HZ_MAX / HZ_MIN) ** (pos / STEPS));
export const hzToPos = (hz: number) =>
  Math.round(Math.min(STEPS, Math.max(0, (Math.log(hz / HZ_MIN) / Math.log(HZ_MAX / HZ_MIN)) * STEPS)));
export const formatHz = (hz: number) =>
  hz < 1000 ? `${Math.round(hz)} Hz` : `${Number((hz / 1000).toFixed(1))} kHz`;

export type ShortcutCapture =
  | { type: 'ignore' }
  | { type: 'cancel' }
  | { type: 'key'; key: string }
  | { type: 'error'; message: string };

const MODIFIERS = new Set(['Shift', 'Control', 'Alt', 'Meta', 'AltGraph', 'CapsLock', 'NumLock', 'Fn']);

/** What a key press means while capturing a pad shortcut: Esc/Tab cancel, modifiers and chords are ignored. */
export function shortcutFromEvent(e: KeyboardEvent): ShortcutCapture {
  if (e.key === 'Escape' || e.key === 'Tab') return { type: 'cancel' };
  if (MODIFIERS.has(e.key) || e.ctrlKey || e.metaKey || e.altKey) return { type: 'ignore' };
  if (e.key === ' ') return { type: 'error', message: 'Space is reserved for Stop all' };
  return { type: 'key', key: keyOf(e) };
}
