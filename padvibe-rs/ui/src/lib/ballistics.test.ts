import { describe, expect, it } from 'vitest';
import { holdMarkerVisible, MeterBallistics } from './ballistics';

describe('MeterBallistics', () => {
  it('rise_is_instant', () => {
    const m = new MeterBallistics();
    expect(m.update(0.8).value).toBe(0.8);
    expect(m.update(1).value).toBe(1);
  });

  it('decay_is_0_85_per_tick', () => {
    const m = new MeterBallistics();
    m.update(0.8);
    expect(m.update(0).value).toBeCloseTo(0.68, 10);
    expect(m.update(0).value).toBeCloseTo(0.578, 10);
    // a lower peak than the displayed value still only decays
    expect(m.update(0.1).value).toBeCloseTo(0.4913, 10);
  });

  it('values_under_0_001_clamp_to_0', () => {
    const m = new MeterBallistics();
    expect(m.update(0.0009).value).toBe(0);
    m.update(0.01);
    let v = 1;
    for (let i = 0; i < 20 && v !== 0; i++) v = m.update(0).value;
    expect(v).toBe(0);
  });

  it('hold_follows_value_then_after_60_ticks_decays_0_95', () => {
    const m = new MeterBallistics();
    expect(m.update(0.8).hold).toBe(0.8);
    for (let i = 0; i < 60; i++) expect(m.update(0).hold).toBe(0.8);
    expect(m.update(0).hold).toBeCloseTo(0.76, 10);
    expect(m.update(0).hold).toBeCloseTo(0.722, 10);
    // a new high resets the hold timer
    expect(m.update(0.9).hold).toBe(0.9);
    for (let i = 0; i < 60; i++) expect(m.update(0).hold).toBe(0.9);
  });

  it('hold_marker_visible_only_when_peak_gt_0_01', () => {
    expect(holdMarkerVisible(0.01)).toBe(false);
    expect(holdMarkerVisible(0.0101)).toBe(true);
    expect(holdMarkerVisible(0)).toBe(false);
  });
});
