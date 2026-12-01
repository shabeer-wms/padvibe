import { getWaveform } from './api';

const TIMEOUT_MS = 12_000;

type Entry = {
  peaks?: number[];
  pending?: Promise<number[] | null>;
  failures: number;
  retryAt: number;
};

/** Per-path waveform cache with a request timeout and exponential retry backoff. */
export class WaveformCache {
  private entries = new Map<string, Entry>();

  constructor(private fetcher: (path: string) => Promise<number[]> = getWaveform) {}

  async get(path: string): Promise<number[] | null> {
    let e = this.entries.get(path);
    if (!e) this.entries.set(path, (e = { failures: 0, retryAt: 0 }));
    if (e.peaks) return e.peaks;
    if (e.pending) return e.pending;
    if (Date.now() < e.retryAt) return null;
    const entry = e;
    return (entry.pending = this.load(path, entry).finally(() => (entry.pending = undefined)));
  }

  private async load(path: string, e: Entry): Promise<number[] | null> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      const timeout = new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject(new Error('waveform timeout')), TIMEOUT_MS);
      });
      e.peaks = await Promise.race([this.fetcher(path), timeout]);
      return e.peaks;
    } catch {
      e.failures++;
      // 1, 2, 4, 8 s, then 30 s from the fifth failure
      const delayS = e.failures >= 5 ? 30 : 1 << (e.failures - 1);
      e.retryAt = Date.now() + delayS * 1000;
      return null;
    } finally {
      clearTimeout(timer);
    }
  }
}
