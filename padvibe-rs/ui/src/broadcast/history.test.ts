import { describe, expect, it } from 'vitest';
import { initialBroadcast } from '../dev/demoBroadcast';
import type { BroadcastView } from '../lib/types';
import { createHistory, nearest, WINDOW_MS } from './history';

const ev = (over: Partial<BroadcastView>): BroadcastView => ({ ...initialBroadcast(), ...over });

describe('dashboard history', () => {
  it('samples_twice_a_second_keeping_the_highest_peak_in_between', () => {
    const h = createHistory();
    expect(h.ingest(ev({ programPeak: { l: 0.1, r: 0.1 } }), 0)).toBe(true);
    expect(h.ingest(ev({ programPeak: { l: 1, r: 0.01 } }), 200)).toBe(false);
    expect(h.ingest(ev({ programPeak: { l: 0.1, r: 0.1 } }), 500)).toBe(true);
    expect(h.samples.map((s) => Math.round(s.l))).toEqual([-20, 0]);
    expect(Math.round(h.samples[1].r)).toBe(-20);
  });

  it('kbps_and_listeners_are_gaps_off_air', () => {
    const h = createHistory();
    h.ingest(ev({ state: 'connecting', kbps: 5, listeners: null }), 0);
    h.ingest(ev({ state: 'live', kbps: 128, listeners: 4 }), 500);
    expect(h.samples.map((s) => [s.kbps, s.listeners])).toEqual([[null, null], [128, 4]]);
  });

  it('marks_overruns_and_reconnects_from_the_counters_or_the_state', () => {
    const h = createHistory();
    h.ingest(ev({ state: 'live', overruns: 0, reconnects: 0 }), 0);
    h.ingest(ev({ state: 'live', overruns: 1, reconnects: 0 }), 100);
    h.ingest(ev({ state: 'reconnecting', overruns: 1, reconnects: 1 }), 200);
    expect(h.markers).toEqual([{ t: 100, kind: 'overrun' }, { t: 200, kind: 'reconnect' }]);
    // an older core without the counters: the state change counts
    const old = createHistory();
    old.ingest(ev({ state: 'live', reconnects: undefined }), 0);
    old.ingest(ev({ state: 'reconnecting', reconnects: undefined }), 100);
    old.ingest(ev({ state: 'reconnecting', reconnects: undefined }), 200);
    expect(old.markers).toEqual([{ t: 100, kind: 'reconnect' }]);
  });

  it('keeps_only_the_last_5_minutes', () => {
    const h = createHistory();
    h.ingest(ev({ overruns: 0 }), 0);
    h.ingest(ev({ overruns: 1 }), 1000);
    h.ingest(ev({ overruns: 1 }), WINDOW_MS + 2000);
    expect(h.samples.map((s) => s.t)).toEqual([WINDOW_MS + 2000]);
    expect(h.markers).toEqual([]);
  });

  it('nearest_skips_gaps', () => {
    const pts = [{ t: 0, v: 1 }, { t: 10, v: null }, { t: 20, v: 3 }];
    expect(nearest(pts, 11)).toEqual({ t: 20, v: 3 });
    expect(nearest(pts, 4)).toEqual({ t: 0, v: 1 });
    expect(nearest([{ t: 0, v: null }], 0)).toBeNull();
  });
});
