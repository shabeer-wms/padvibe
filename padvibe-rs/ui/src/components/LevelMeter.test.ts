import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { levels } from '../lib/stores';
import LevelMeter from './LevelMeter.svelte';

const fills: number[][] = [];
let comp: ReturnType<typeof mount> | undefined;

beforeEach(() => {
  vi.useFakeTimers();
  fills.length = 0;
  HTMLCanvasElement.prototype.getContext = (() => {
    const ctx = {
      fillStyle: '' as unknown,
      setTransform() {},
      createLinearGradient: () => ({ addColorStop() {} }),
      fillRect: (...a: number[]) => fills.push([...a, typeof ctx.fillStyle === 'string' ? 1 : 0]),
    };
    return ctx;
  }) as never;
});
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  levels.set(null);
  vi.useRealTimers();
});

// The mask is the flat-colored fill from y = 0 (the gradient fill is an object, the hold line is 2 px).
const masks = () => fills.filter((f) => f[1] === 0 && f[4] === 1 && f[3] !== 2).map((f) => f[3]);
const L = (peakL: number) => ({ peakL, peakR: 0, rmsL: 0, rmsR: 0 });

describe('LevelMeter', () => {
  it('meter_bar_uses_ballistics_in_raf', () => {
    comp = mount(LevelMeter, { target: document.body, props: { channel: 'l', height: 200 } });
    flushSync();
    expect(masks()).toEqual([200]); // idle draw, bar dark

    levels.set(L(1));
    vi.advanceTimersByTime(16); // instant rise
    vi.advanceTimersByTime(16); // * 0.85
    vi.advanceTimersByTime(16); // * 0.85
    expect(masks().slice(1, 4)).toEqual([0, 30, 56]);
  });

  it('meter_draws_only_on_change_and_goes_idle', () => {
    comp = mount(LevelMeter, { target: document.body, props: { channel: 'l', height: 200 } });
    flushSync();
    levels.set(L(0.5));
    vi.advanceTimersByTime(10_000);
    const n = fills.length;
    expect(masks().at(-1)).toBe(200);
    vi.advanceTimersByTime(10_000);
    expect(fills.length).toBe(n); // loop stopped, nothing redrawn
    expect(vi.getTimerCount()).toBe(0);

    levels.set(L(0.5)); // identical value again must wake the loop
    vi.advanceTimersByTime(16);
    expect(fills.length).toBeGreaterThan(n);
  });
});
