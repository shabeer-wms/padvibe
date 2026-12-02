// Client-side history for the dashboard graphs: the last 5 minutes of `broadcast` events, one
// sample per 500 ms (the program peak is the highest seen in that interval, so clips survive).
import type { BroadcastView } from '../lib/types';
import { toDb } from './meter';

export const WINDOW_MS = 5 * 60_000;
export const STEP_MS = 500;

export interface Sample {
  t: number;
  /** Program peak in dB (-60..0). */
  l: number;
  r: number;
  /** null while off air (a gap in the graph). */
  kbps: number | null;
  listeners: number | null;
}
export interface Marker {
  t: number;
  kind: 'overrun' | 'reconnect';
}

export function createHistory() {
  const samples: Sample[] = [];
  const markers: Marker[] = [];
  let l = 0;
  let r = 0;
  let lastT = -Infinity;
  let prev: BroadcastView | null = null;

  /** Folds one event in at `t` (epoch ms); true when a sample was taken. */
  function ingest(b: BroadcastView, t: number) {
    l = Math.max(l, b.programPeak.l);
    r = Math.max(r, b.programPeak.r);
    if (prev) {
      if ((b.overruns ?? 0) > (prev.overruns ?? 0)) markers.push({ t, kind: 'overrun' });
      const reconnected =
        b.reconnects != null && prev.reconnects != null
          ? b.reconnects > prev.reconnects
          : b.state === 'reconnecting' && prev.state !== 'reconnecting';
      if (reconnected) markers.push({ t, kind: 'reconnect' });
    }
    prev = b;
    if (t - lastT < STEP_MS) return false;
    const live = b.state === 'live';
    samples.push({ t, l: toDb(l), r: toDb(r), kbps: live ? (b.kbps ?? null) : null, listeners: live ? b.listeners : null });
    l = r = 0;
    lastT = t;
    // ponytail: Array.shift is O(n) on ~600 samples twice a second; a ring index if this ever shows up
    while (samples.length && samples[0].t < t - WINDOW_MS) samples.shift();
    while (markers.length && markers[0].t < t - WINDOW_MS) markers.shift();
    return true;
  }
  return { samples, markers, ingest };
}

/** The point nearest to `t` that has a value, or null. */
export function nearest<P extends { t: number; v: number | null }>(pts: P[], t: number): P | null {
  let best: P | null = null;
  for (const p of pts) if (p.v != null && (!best || Math.abs(p.t - t) < Math.abs(best.t - t))) best = p;
  return best;
}
