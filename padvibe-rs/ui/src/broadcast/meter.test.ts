import { describe, expect, it } from 'vitest';
import { DbBallistics, dbFrac, fmtDb, toDb, zone } from './meter';

describe('db meter maths', () => {
  it('converts_linear_peaks_to_db_on_a_minus_60_to_0_scale', () => {
    expect(toDb(1)).toBe(0);
    expect(toDb(0.1)).toBeCloseTo(-20);
    expect(toDb(0)).toBe(-60);
    expect(toDb(1e-6)).toBe(-60);
    expect([dbFrac(-60), dbFrac(-30), dbFrac(0), dbFrac(3)]).toEqual([0, 0.5, 1, 1]);
    expect([zone(-30), zone(-12), zone(-3)]).toEqual(['ok', 'hot', 'over']);
    expect([fmtDb(-60), fmtDb(-12.34)]).toEqual(['-∞', '-12.3']);
  });

  it('rises_at_once_falls_slowly_and_holds_the_peak_for_1_5_s', () => {
    const m = new DbBallistics();
    m.update(1, 0);
    expect([m.db, m.hold]).toEqual([0, 0]);
    m.update(0, 500); // 24 dB/s fall
    expect(m.db).toBeCloseTo(-12);
    expect(m.hold).toBe(0);
    m.update(0, 1500);
    expect(m.hold).toBe(0); // still inside the 1.5 s hold
    m.update(0, 1600);
    expect(m.hold).toBeLessThan(0);
    for (let t = 1700; t < 6000; t += 100) m.update(0, t);
    expect(m.idle).toBe(true);
  });
});
