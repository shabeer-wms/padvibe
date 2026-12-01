// Fader position <-> audio gain. Same maths as the Rust core (`src/audio/taper.rs`):
// every volume in the UI is a position p in [0, 1] and the audio gain is p^3 (-60 dB at 0.1,
// -18 dB at 0.5, unity at the top, silence at 0).
/** Clamp to 0..1; NaN becomes 0. The one helper for positions and gains in the UI. */
export const clamp01 = (x: number) => (Number.isFinite(x) ? Math.min(1, Math.max(0, x)) : 0);

export const positionToGain = (p: number) => clamp01(p) ** 3;
export const gainToPosition = (g: number) => Math.cbrt(clamp01(g));
/** `-Infinity` at position 0. */
export const positionToDb = (p: number) => 60 * Math.log10(clamp01(p));

/** `-18.1 dB`, `0.0 dB`, `-∞ dB`. */
export function formatDb(p: number): string {
  const db = positionToDb(p);
  if (db === -Infinity) return '-∞ dB';
  const s = db.toFixed(1);
  return `${s === '-0.0' ? '0.0' : s} dB`;
}
