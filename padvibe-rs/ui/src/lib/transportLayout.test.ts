import { describe, expect, it } from 'vitest';
import {
  COMPACT_BELOW, GAP, GLYPH, PAD_X, PILL_FULL, TIME_BOTH, TIME_POSITION, transportLayout, type PadState,
} from './transportLayout';

const states: PadState[] = ['empty', 'stopped', 'starting', 'playing', 'paused'];

describe('transportLayout', () => {
  it('an empty pad has neither pill nor time', () => {
    for (const hovered of [false, true]) {
      expect(transportLayout(176, 'empty', hovered)).toEqual({ pill: 'none', time: 'none' });
    }
  });

  it('a stopped pad shows its total, and the pill only while hovered or focused', () => {
    expect(transportLayout(176, 'stopped', false)).toEqual({ pill: 'none', time: 'duration' });
    expect(transportLayout(176, 'stopped', true)).toEqual({ pill: 'full', time: 'duration' });
  });

  it('a starting pad shows the pill and the total', () => {
    expect(transportLayout(200, 'starting', false)).toEqual({ pill: 'full', time: 'duration' });
  });

  it('a playing or paused pad always has the pill, with the position at the usual 176 px tile', () => {
    for (const s of ['playing', 'paused'] as const) {
      expect(transportLayout(176, s, false)).toEqual({ pill: 'full', time: 'position' });
      expect(transportLayout(176, s, true)).toEqual({ pill: 'full', time: 'position' });
    }
  });

  it('shows position / total exactly when glyph, both times, gap and the pill fit', () => {
    const needed = PAD_X + GLYPH + TIME_BOTH + GAP + PILL_FULL; // 22 + 18 + 73 + 6 + 96
    expect(needed).toBe(215);
    expect(transportLayout(needed - 1, 'playing', false).time).toBe('position');
    expect(transportLayout(needed, 'playing', false).time).toBe('both');
    expect(transportLayout(300, 'paused', false).time).toBe('both');
  });

  it('the 176 px arithmetic: position fits next to the pill, position / total does not', () => {
    const inner = 176 - PAD_X; // 154
    expect(GLYPH + TIME_POSITION + GAP + PILL_FULL).toBeLessThanOrEqual(inner);
    expect(GLYPH + TIME_BOTH + GAP + PILL_FULL).toBeGreaterThan(inner);
  });

  it('narrow tiles (under 150 px) keep only restart and stop', () => {
    expect(COMPACT_BELOW).toBe(150);
    for (const s of ['starting', 'playing', 'paused'] as const) {
      expect(transportLayout(149, s, false).pill).toBe('narrow');
      expect(transportLayout(150, s, false).pill).toBe('full');
    }
    expect(transportLayout(149, 'stopped', true).pill).toBe('narrow');
    expect(transportLayout(149, 'stopped', false).pill).toBe('none');
  });

  it('an unmeasured tile (width 0) is treated as roomy', () => {
    expect(transportLayout(0, 'playing', false)).toEqual({ pill: 'full', time: 'both' });
  });

  it('the time never depends on hover: revealing the pill cannot move it', () => {
    for (const s of states) {
      for (let w = 0; w <= 400; w += 5) {
        expect(transportLayout(w, s, true).time).toBe(transportLayout(w, s, false).time);
      }
    }
  });
});
