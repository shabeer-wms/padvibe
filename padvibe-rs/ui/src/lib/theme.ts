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
