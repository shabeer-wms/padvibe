export type PadState = 'empty' | 'stopped' | 'starting' | 'playing' | 'paused';
export interface TransportLayout {
  /** The transport pill: all four buttons, only restart and stop, or not shown. */
  pill: 'none' | 'narrow' | 'full';
  /** What the time label says: nothing, the total, the position, or `position / total`. */
  time: 'none' | 'duration' | 'position' | 'both';
}

// Bottom row arithmetic, in px (tile padding 11 + 11, 6 px gaps).
// The mono 11 px label is 6.6 px a character: "0:42 / 1:30" is 11 characters, "0:42" about 4 to 5.
export const PAD_X = 22;
export const GLYPH = 18; // 12 px play/pause glyph + 6 px gap
export const GAP = 6; // between the time and the pill
export const TIME_BOTH = 73;
export const TIME_POSITION = 33;
export const PILL_FULL = 96; // 4 buttons of 24
export const PILL_NARROW = 48;
export const COMPACT_BELOW = 150;

/**
 * What the bottom row of a pad tile shows at this tile width. The time never depends on `hovered`
 * (so revealing the pill on a stopped tile moves nothing): a playing or paused pad has the pill
 * anyway, and a stopped one shows only its total. Width 0 means "not measured yet": roomy.
 * At the usual 176 px the position fits beside the pill and `position / total` does not (needs 215);
 * the total is then the tile's `title` and the seek bar's `aria-valuetext`.
 */
export function transportLayout(width: number, state: PadState, hovered: boolean): TransportLayout {
  if (state === 'empty') return { pill: 'none', time: 'none' };
  const live = state !== 'stopped';
  const pill = !live && !hovered ? 'none' : width > 0 && width < COMPACT_BELOW ? 'narrow' : 'full';
  if (state !== 'playing' && state !== 'paused') return { pill, time: 'duration' };
  const pillW = pill === 'narrow' ? PILL_NARROW : PILL_FULL; // a playing or paused pad always has it
  const bothFit = width === 0 || width - PAD_X >= GLYPH + TIME_BOTH + GAP + pillW;
  return { pill, time: bothFit ? 'both' : 'position' };
}
