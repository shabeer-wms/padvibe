import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { WaveformCache } from './waveforms';

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe('WaveformCache', () => {
  it('caches_per_path', async () => {
    const fetcher = vi.fn(async (p: string) => [p.length]);
    const c = new WaveformCache(fetcher);
    expect(await c.get('a.wav')).toEqual([5]);
    expect(await c.get('a.wav')).toEqual([5]);
    expect(await c.get('bb.wav')).toEqual([6]);
    expect(fetcher).toHaveBeenCalledTimes(2);
  });

  it('shares_one_request_for_concurrent_gets', async () => {
    const fetcher = vi.fn(async () => [1]);
    const c = new WaveformCache(fetcher);
    await Promise.all([c.get('a'), c.get('a')]);
    expect(fetcher).toHaveBeenCalledTimes(1);
  });

  it('times_out_at_12s', async () => {
    const c = new WaveformCache(() => new Promise<number[]>(() => {}));
    let result: number[] | null | undefined;
    void c.get('a').then((r) => (result = r));
    await vi.advanceTimersByTimeAsync(11_999);
    expect(result).toBeUndefined();
    await vi.advanceTimersByTimeAsync(1);
    expect(result).toBeNull();
  });

  it('backoff_is_1_2_4_8_then_30s_from_fifth_failure', async () => {
    const fetcher = vi.fn(async (): Promise<number[]> => {
      throw new Error('decode failed');
    });
    const c = new WaveformCache(fetcher);
    let calls = 0;
    for (const delayMs of [1000, 2000, 4000, 8000, 30_000, 30_000]) {
      expect(await c.get('a')).toBeNull();
      expect(fetcher).toHaveBeenCalledTimes(++calls);
      // inside the window: no new request
      await vi.advanceTimersByTimeAsync(delayMs - 1);
      expect(await c.get('a')).toBeNull();
      expect(fetcher).toHaveBeenCalledTimes(calls);
      // window over: next get retries
      await vi.advanceTimersByTimeAsync(1);
    }
  });

  it('success_after_failure_is_cached', async () => {
    const fetcher = vi.fn<(p: string) => Promise<number[]>>()
      .mockRejectedValueOnce(new Error('x'))
      .mockResolvedValue([0.5]);
    const c = new WaveformCache(fetcher);
    expect(await c.get('a')).toBeNull();
    await vi.advanceTimersByTimeAsync(1000);
    expect(await c.get('a')).toEqual([0.5]);
    expect(await c.get('a')).toEqual([0.5]);
    expect(fetcher).toHaveBeenCalledTimes(2);
  });
});
