import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { describe, expect, it } from 'vitest';
import { mockTauri } from './mockTauri';

describe('mockTauri', () => {
  it('answers invoke from handlers and records calls', async () => {
    const tauri = mockTauri({ play_pad: (a) => `played ${a.i}`, get_state: { ok: 1 } });
    expect(await invoke('play_pad', { i: 3 })).toBe('played 3');
    expect(await invoke('get_state')).toEqual({ ok: 1 });
    expect(tauri.lastArgs('play_pad')).toEqual({ i: 3 });
    expect(tauri.calls.map((c) => c.cmd)).toEqual(['play_pad', 'get_state']);
  });

  it('delivers emitted events to listen handlers until unlistened', async () => {
    const tauri = mockTauri();
    const got: unknown[] = [];
    const unlisten = await listen('notice', (e) => got.push(e.payload));
    await tauri.emit('notice', 'hello');
    unlisten();
    await tauri.emit('notice', 'ignored');
    expect(got).toEqual(['hello']);
  });
});
