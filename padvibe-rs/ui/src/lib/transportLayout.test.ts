import { describe, expect, it } from 'vitest';
import { formatTime } from './format';
import { neededWidth, PAD_X, transportLayout, type PadState, type Pill } from './transportLayout';

const lay = (width: number, state: PadState, hovered: boolean, pos: string, total: string) =>
  transportLayout({ width, state, hovered, positionText: pos, totalText: total });

const WIDTHS = [150, 176, 190, 215, 220, 233, 260];
const POSITIONS = ['0:42', '10:00', '99:59'];
const TOTALS = ['1:30', '12:00', '99:59'];
const STATES: PadState[] = ['stopped', 'starting', 'playing', 'paused'];

describe('transportLayout', () => {
  it('an empty pad has neither pill nor label', () => {
    for (const hovered of [false, true]) {
      expect(lay(176, 'empty', hovered, '0:00', '0:00')).toEqual({ pill: 'none', time: 'none', label: '' });
    }
  });

  it('the budget, worked by hand for a 176 px tile (154 px inside the padding)', () => {
    // glyph 12 + gap 6 + label + gap 6 (to the spacer) + gap 6 (to the pill) + pill; 0.6 em x 11 px = 6.6 px a char
    expect(neededWidth(4, 'full')).toBe(12 + 6 + (27 + 1) + 6 + 6 + 96); // 0:42 -> 154
    expect(neededWidth(5, 'full')).toBe(12 + 6 + (33 + 1) + 6 + 6 + 96); // 10:00 -> 160
    expect(neededWidth(11, 'full')).toBe(12 + 6 + (73 + 1) + 6 + 6 + 96); // 0:42 / 1:30 -> 200
    expect(neededWidth(4, 'none')).toBe(12 + 6 + 28 + 6); // the spacer's gap is there even with no pill
    expect(176 - 2 * PAD_X).toBe(154);
  });

  it.each([
    [176, 'playing', '0:42', '1:30', { pill: 'full', time: 'position' }],
    [221, 'playing', '0:42', '1:30', { pill: 'full', time: 'position' }],
    [222, 'playing', '0:42', '1:30', { pill: 'full', time: 'both' }],
    [176, 'playing', '10:00', '12:00', { pill: 'narrow', time: 'position' }],
    [176, 'paused', '99:59', '99:59', { pill: 'narrow', time: 'position' }],
    [150, 'playing', '0:42', '1:30', { pill: 'narrow', time: 'position' }],
    [100, 'playing', '0:42', '1:30', { pill: 'none', time: 'position' }],
    [176, 'stopped', '0:00', '99:59', { pill: 'narrow', time: 'duration' }],
    [176, 'starting', '0:00', '1:30', { pill: 'full', time: 'duration' }],
  ] as const)('%i px, %s %s / %s', (w, state, pos, total, want) => {
    const l = lay(w, state, true, pos, total);
    expect({ pill: l.pill, time: l.time }).toEqual(want);
  });

  it('a stopped tile shows the pill only while hovered, and the label is the total either way', () => {
    expect(lay(176, 'stopped', false, '0:00', '1:30')).toEqual({ pill: 'none', time: 'duration', label: '1:30' });
    expect(lay(176, 'stopped', true, '0:00', '1:30')).toEqual({ pill: 'full', time: 'duration', label: '1:30' });
  });

  it('the label of a stopped tile is identical hovered and not, at every width and total', () => {
    for (const total of [...TOTALS, '0:12', '62:05', '100:00']) {
      for (let w = 0; w <= 400; w += 1) {
        expect(lay(w, 'stopped', true, '0:00', total).label).toBe(lay(w, 'stopped', false, '0:00', total).label);
        expect(lay(w, 'stopped', true, '0:00', total).time).toBe('duration');
      }
    }
  });

  it('revealing the pill never needs more than the label had: it only shows when it fits', () => {
    for (const total of TOTALS) {
      for (const w of WIDTHS) {
        const l = lay(w, 'stopped', true, '0:00', total);
        expect(w - 2 * PAD_X).toBeGreaterThanOrEqual(neededWidth(l.label.length, l.pill));
      }
    }
  });

  // The table of the brief: what is chosen always fits (needed from the same constants as the model).
  const cases = WIDTHS.flatMap((w) => POSITIONS.flatMap((p) => TOTALS.map((t) => [w, p, t] as const)));
  it.each(cases)('%i px, %s / %s: every state fits what it chose', (w, pos, total) => {
    for (const state of STATES) {
      for (const hovered of [false, true]) {
        const l = lay(w, state, hovered, pos, total);
        const pill: Pill = l.pill;
        expect(w - 2 * PAD_X, `${state} ${hovered} -> ${l.pill} ${l.label}`).toBeGreaterThanOrEqual(neededWidth(l.label.length, pill));
      }
    }
  });

  it('degrades in a fixed order as the tile narrows: both + full, position + full, position + narrow, position', () => {
    const seen = new Set<string>();
    const order = [];
    for (let w = 400; w >= 100; w--) {
      const l = lay(w, 'playing', false, '0:42', '1:30');
      const k = `${l.time}/${l.pill}`;
      if (!seen.has(k)) order.push(k), seen.add(k);
    }
    expect(order).toEqual(['both/full', 'position/full', 'position/narrow', 'position/none']);
  });

  it('never clips any valid time string up to 99:59 / 99:59 once there is room for the label alone', () => {
    for (let w = 100; w <= 400; w++) {
      for (const state of STATES) {
        const l = lay(w, state, true, '99:59', '99:59');
        const alone = neededWidth(l.label.length, 'none');
        if (w - 2 * PAD_X >= alone) {
          expect(w - 2 * PAD_X).toBeGreaterThanOrEqual(neededWidth(l.label.length, l.pill));
        }
      }
    }
  });

  it('formatTime lengths: m:ss, mm:ss, and 100:00 for a hundred minutes', () => {
    expect([42, 600, 3725, 5999, 6000].map((s) => formatTime(s))).toEqual(['0:42', '10:00', '62:05', '99:59', '100:00']);
  });

  it('an unmeasured tile (width 0) is answered roomy; PadTile keeps the row invisible until it is measured', () => {
    expect(lay(0, 'playing', false, '0:42', '1:30')).toEqual({ pill: 'full', time: 'both', label: '0:42 / 1:30' });
  });
});
