import { describe, expect, it } from 'vitest';
import { clamp01, formatDb, gainToPosition, positionToDb, positionToGain } from './taper';

describe('audio taper (same values as the Rust core)', () => {
  it.each([
    [1, 1],
    [0.9, 0.729],
    [0.75, 0.421875],
    [0.5, 0.125],
    [0.25, 0.015625],
    [0, 0],
  ])('position_%s_has_gain_%s', (p, g) => expect(positionToGain(p)).toBeCloseTo(g, 9));

  it('clamp01_is_the_one_nan_safe_helper', () => {
    expect([clamp01(NaN), clamp01(-3), clamp01(0.4), clamp01(9)]).toEqual([0, 0, 0.4, 1]);
  });

  it('clamps_and_survives_NaN', () => {
    expect(positionToGain(NaN)).toBe(0);
    expect(positionToGain(2)).toBe(1);
    expect(positionToGain(-1)).toBe(0);
    expect(gainToPosition(NaN)).toBe(0);
    expect(gainToPosition(5)).toBe(1);
    expect(gainToPosition(-1)).toBe(0);
    expect(positionToDb(NaN)).toBe(-Infinity);
  });

  it('db_follows_60_log10_of_the_position', () => {
    expect(positionToDb(1)).toBe(0);
    expect(positionToDb(0.5)).toBeCloseTo(-18.06, 2);
    expect(positionToDb(0.9)).toBeCloseTo(-2.75, 2);
    expect(positionToDb(0.1)).toBeCloseTo(-60, 6);
    expect(positionToDb(0)).toBe(-Infinity);
  });

  it('round_trips_position_through_gain', () => {
    for (const p of [0, 0.01, 0.1, 0.33, 0.5, 0.75, 0.9, 1]) expect(gainToPosition(positionToGain(p))).toBeCloseTo(p, 9);
  });

  it('formats_one_decimal_with_infinity_and_no_negative_zero', () => {
    expect(formatDb(0)).toBe('-∞ dB');
    expect(formatDb(1)).toBe('0.0 dB');
    expect(formatDb(0.5)).toBe('-18.1 dB');
    expect(formatDb(0.9999)).toBe('0.0 dB');
    expect(formatDb(NaN)).toBe('-∞ dB');
  });
});
