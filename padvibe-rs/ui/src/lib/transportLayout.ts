export type PadState = 'empty' | 'stopped' | 'starting' | 'playing' | 'paused';
export type Pill = 'none' | 'narrow' | 'full';
export interface TransportLayout {
  /** The transport pill: all four buttons, only restart and stop, or not shown. */
  pill: Pill;
  /** Which label: nothing, the total, the position, or `position / total`. */
  time: 'none' | 'duration' | 'position' | 'both';
  /** The label text itself, so the width that was budgeted is the width that is drawn. */
  label: string;
}

// The bottom row of a pad tile, in px. PadTile hands the first four to the CSS as custom properties
// (--pad-x, --gap, --btn) and to the glyph's width attribute, so the model and the stylesheet cannot
// drift. Row: `.bottom` is `display: flex; gap: GAP` over glyph, time, an empty flexible spacer and
// the pill, so between the time and the pill there are two gaps (time-spacer, spacer-pill).
export const PAD_X = 11; // .content horizontal padding, each side
export const GAP = 6;
export const GLYPH_W = 12; // play / pause glyph
export const BTN = 24; // one pill button
export const PILL_FULL = 4 * BTN;
export const PILL_NARROW = 2 * BTN;
/** The mono label at 11 px: JetBrains Mono's advance is 0.6 em. */
export const CHAR = 6.6;
const SLACK = 1; // sub-pixel rounding of the text run

/** The inner width a bottom row needs for a `chars` long label and this pill. */
export function neededWidth(chars: number, pill: Pill): number {
  const pillW = pill === 'none' ? 0 : GAP + (pill === 'full' ? PILL_FULL : PILL_NARROW);
  return GLYPH_W + GAP + Math.ceil(chars * CHAR) + SLACK + GAP + pillW;
}

const fits = (width: number, label: string, pill: Pill) => width - 2 * PAD_X >= neededWidth(label.length, pill);

/**
 * What the bottom row of a pad tile shows at this tile `width`, for the label strings it would use
 * (`positionText` and `totalText`, from `formatTime`). Nothing is ever clipped: playing and paused
 * pads try position / total with the full pill, then the position with the full pill, then with the
 * restart and stop pair, then the position alone. A stopped or starting pad shows its total and the
 * widest pill that fits next to it. The label never depends on `hovered`, so revealing the pill on a
 * stopped tile moves nothing; if the pill does not fit it stays hidden on hover too. Width 0 means
 * "not measured yet": PadTile keeps the row invisible until it is, so that answer is never painted.
 */
export function transportLayout(a: {
  width: number;
  state: PadState;
  hovered: boolean;
  positionText: string;
  totalText: string;
}): TransportLayout {
  const { state, positionText, totalText } = a;
  const width = a.width || Infinity;
  if (state === 'empty') return { pill: 'none', time: 'none', label: '' };

  const live = state === 'playing' || state === 'paused';
  const wantsPill = state === 'starting' || live || a.hovered;
  const widest = (label: string, pills: Pill[]): Pill => pills.find((p) => fits(width, label, p)) ?? 'none';

  if (!live) {
    const pill = wantsPill ? widest(totalText, ['full', 'narrow']) : 'none';
    return { pill, time: 'duration', label: totalText };
  }
  const both = `${positionText} / ${totalText}`;
  if (fits(width, both, 'full')) return { pill: 'full', time: 'both', label: both };
  return { pill: widest(positionText, ['full', 'narrow']), time: 'position', label: positionText };
}
