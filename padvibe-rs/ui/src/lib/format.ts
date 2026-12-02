/** `m:ss`, truncated to whole seconds. */
export function formatTime(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}

/** `MM:SS`, rounded to the nearest second. */
export function formatRemaining(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  return `${String(Math.floor(s / 60)).padStart(2, '0')}:${String(s % 60).padStart(2, '0')}`;
}

/** `h:mm:ss` (time on air). */
export function formatElapsed(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  return `${Math.floor(s / 3600)}:${String(Math.floor(s / 60) % 60).padStart(2, '0')}:${String(s % 60).padStart(2, '0')}`;
}

/** Local wall-clock `HH:MM:SS` of an epoch-ms time. */
export const formatClock = (ms: number) => new Date(ms).toTimeString().slice(0, 8);

const TILE_WIDTH = 176;
const GAP = 10;

/** Pad grid columns: `clamp(floor((w+10)/(176+10)), 2, preferred)`. */
export function gridColumns(width: number, preferred: number): number {
  return Math.max(2, Math.min(preferred, Math.floor((width + GAP) / (TILE_WIDTH + GAP))));
}
