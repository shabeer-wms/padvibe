/** `clamp(0.55 * h, 28, 220)` px for a window `h` px tall. */
export const timerFontSize = (h: number): number => Math.min(220, Math.max(28, 0.55 * h));
