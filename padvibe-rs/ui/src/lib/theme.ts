import type { SettingsView } from './types';

/** Pad palette hues (design canvas); a pad's `color` indexes this modulo 12. */
export const PAD_HUES = [262, 200, 150, 28, 340, 48, 180, 300, 10, 120, 225, 70];

export const padHue = (color: number | null): number => PAD_HUES[(color ?? 0) % PAD_HUES.length];

/** Apply Settings → Theme: `system` removes the override so prefers-color-scheme decides. */
export function applyTheme(mode: SettingsView['themeMode']): void {
  const root = document.documentElement;
  if (mode === 'light' || mode === 'dark') root.dataset.theme = mode;
  else delete root.dataset.theme;
}

/**
 * Full-colour pad fills: the 12 palette hues as dark, saturated colours so white text stays
 * readable (each is at least 4.5:1 against white). Stored on a pad as ARGB via `paletteArgb`.
 */
export const PAD_PALETTE = [
  '#5b3fd1', '#1f6aa5', '#137a52', '#b4501a', '#b0275c', '#8f650c',
  '#13737a', '#8a2ea3', '#b8352a', '#3b7d1d', '#3446b0', '#66711a',
];
const PALETTE_NAMES = ['Violet', 'Blue', 'Green', 'Orange', 'Pink', 'Amber', 'Teal', 'Purple', 'Red', 'Leaf', 'Indigo', 'Olive'];
export const paletteEntries = PAD_PALETTE.map((hex, k) => ({ name: PALETTE_NAMES[k], hex, argb: hexToArgb(hex)! }));

/** The core stores this for "no colour chosen" (Rust `DEFAULT_PAD_COLOR`). */
export const DEFAULT_PAD_COLOR = 0xffb0bec5;

/** `#rgb` / `#rrggbb` (the # optional) to opaque ARGB, or null when it is not a hex colour. */
export function hexToArgb(hex: string): number | null {
  let h = hex.trim().replace(/^#/, '');
  if (/^[0-9a-f]{3}$/i.test(h)) h = [...h].map((c) => c + c).join('');
  return /^[0-9a-f]{6}$/i.test(h) ? 0xff000000 + parseInt(h, 16) : null;
}

/**
 * The CSS colour of a pad tile. An explicit colour wins: ARGB from the core, or (older fixtures and
 * the demo) a palette index below 12. Without one the pad gets a stable palette hue from its slot:
 * `slot * 5 + 7` mod 12 visits all 12 hues before repeating, so neighbours never match.
 */
export function padColor(color: number | null, slot: number): string {
  if (color != null && color !== DEFAULT_PAD_COLOR) {
    if (color >= 0 && color < PAD_PALETTE.length) return PAD_PALETTE[color];
    return `#${(color & 0xffffff).toString(16).padStart(6, '0')}`;
  }
  return PAD_PALETTE[(slot * 5 + 7) % PAD_PALETTE.length];
}

/** White or near-black, whichever reads better on `hex` (custom colours can be light). */
export function textOn(hex: string): string {
  const n = parseInt(hex.slice(1), 16);
  const lin = (c: number) => ((c /= 255) <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  const L = 0.2126 * lin(n >> 16) + 0.7152 * lin((n >> 8) & 255) + 0.0722 * lin(n & 255);
  return L > 0.18 ? '#111111' : '#ffffff';
}
