import { get } from 'svelte/store';
import { describe, expect, it, vi } from 'vitest';
import { mockTauri } from '../test/mockTauri';
import { broadcast, decks, engineStatus, initStores, levels, notices, onFileDrop, state, transport } from './stores';
import type { StateSnapshot } from './types';

const snap = {
  banks: [],
  settings: { themeMode: 'dark' },
  engine: { status: 'ready', message: null },
} as unknown as StateSnapshot;

describe('stores', () => {
  it('load_state_then_follow_events', async () => {
    const tauri = mockTauri({ get_state: snap });
    const detach = await initStores();
    expect(get(state)).toEqual(snap);
    expect(get(engineStatus)?.status).toBe('ready');
    expect(document.documentElement.dataset.theme).toBe('dark');

    await tauri.emit('transport', { activeVoices: 2 });
    await tauri.emit('levels', { peakL: 0.5 });
    await tauri.emit('notice', 'Saved');
    expect(get(transport)?.activeVoices).toBe(2);
    expect(get(levels)?.peakL).toBe(0.5);
    expect(get(notices).map((n) => n.text)).toContain('Saved');

    await tauri.emit('state', {
      ...snap,
      settings: { themeMode: 'system' },
      engine: { status: 'error', message: 'x' },
    });
    expect(get(engineStatus)?.status).toBe('error');
    expect(document.documentElement.dataset.theme).toBeUndefined();
    expect(get(state)?.settings.themeMode).toBe('system');

    const drops = vi.fn();
    await onFileDrop(drops);
    await tauri.emit('file_drop', { paths: ['/a.wav'], x: 1, y: 2 });
    expect(drops).toHaveBeenCalledWith({ paths: ['/a.wav'], x: 1, y: 2 });

    detach();
    await tauri.emit('levels', { peakL: 0.9 });
    expect(get(levels)?.peakL).toBe(0.5);
  });

  it('broadcast_and_decks_come_from_the_snapshot_and_their_own_events', async () => {
    const tauri = mockTauri({ get_state: { ...snap, broadcast: { state: 'idle' }, decks: { count: 2 } } });
    const detach = await initStores();
    expect(get(broadcast)?.state).toBe('idle');
    expect(get(decks)?.count).toBe(2);
    await tauri.emit('broadcast', { state: 'live' });
    await tauri.emit('deckState', { count: 3 });
    expect(get(broadcast)?.state).toBe('live');
    expect(get(decks)?.count).toBe(3);
    detach();
  });
});
