import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { StateSnapshot } from '../lib/types';

import { startDemo } from './demoBackend';

// The demo's state lives in the module, so the tests below build on each other; its IPC mock is
// cleared after every test, hence installed again here, and its tickers must not outlive a test.
beforeEach(() => {
  vi.useFakeTimers();
  startDemo();
});
afterEach(() => vi.clearAllTimers());

const pads = async () => {
  const s = await invoke<StateSnapshot>('get_state');
  return s.banks[s.activeBank].pads;
};

describe('demo backend pads', () => {
  it('add_pad_appends_an_empty_pad_and_publishes_the_state', async () => {
    const seen: number[] = [];
    await listen<StateSnapshot>('state', (e) => seen.push(e.payload.banks[0].pads.length));
    const n = (await pads()).length;
    await invoke('add_pad');
    const after = await pads();
    expect(after).toHaveLength(n + 1);
    expect(after.at(-1)).toMatchObject({ name: `Pad ${n + 1}`, state: 'empty', path: null, isBackground: false });
    await vi.waitFor(() => expect(seen).toContain(n + 1));
  });

  it('remove_pad_shifts_later_pads_up', async () => {
    const before = await pads();
    await invoke('remove_pad', { i: 0 });
    const after = await pads();
    expect(after).toHaveLength(before.length - 1);
    expect(after[0].name).toBe(before[1].name);
  });

  it('the_last_pad_of_a_bank_cannot_be_removed', async () => {
    await invoke('switch_tab', { i: 2 }); // Live set
    while ((await pads()).length > 1) await invoke('remove_pad', { i: 0 });
    await expect(invoke('remove_pad', { i: 0 })).rejects.toThrow(/last pad/i);
    expect(await pads()).toHaveLength(1);
  });

  it('assigning_a_fader_takes_its_volume', async () => {
    await invoke('switch_tab', { i: 0 });
    await invoke('assign_pad_fader', { i: 0, fader: 'f2' });
    const s = await invoke<StateSnapshot>('get_state');
    expect(s.banks[0].pads[0]).toMatchObject({ faderId: 'f2', volume: s.faders.find((f) => f.id === 'f2')!.volume });
  });
});
