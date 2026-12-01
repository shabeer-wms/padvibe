import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { mockTauri } from '../test/mockTauri';
import { emptyPad, pad } from '../test/fixtures';
import { get } from 'svelte/store';
import { notices, state, transport } from '../lib/stores';
import type { StateSnapshot } from '../lib/types';
import PadGrid from './PadGrid.svelte';

let comp: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
  state.set(null);
  transport.set(null);
});

const snapshot = (pads = [pad(), pad({ name: 'B' }), emptyPad(), pad({ name: 'Rain', isBackground: true }), pad({ name: 'Fire', isBackground: true })]) =>
  ({ banks: [{ id: 'b', name: 'Main', pads }], activeBank: 0, settings: { gridColumns: 5 } }) as unknown as StateSnapshot;

describe('PadGrid', () => {
  it('grid_splits_foreground_and_background_sections', () => {
    mockTauri({ get_waveform: [] });
    state.set(snapshot());
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    const idx = (s: string) => [...document.querySelectorAll(`[data-section=${s}] [data-pad]`)].map((e) => e.getAttribute('data-pad'));
    expect(idx('foreground')).toEqual(['0', '1', '2']);
    expect(idx('background')).toEqual(['3', '4']);
    expect(document.querySelector('[data-section=foreground] .count')!.textContent).toBe('2 / 3');
    expect(document.querySelector('[data-section=background] .count')!.textContent).toBe('2 / 2');
    expect(document.body.textContent).toContain('excluded from the API and the master timer');
  });

  it('live_transport_state_overrides_the_snapshot', () => {
    mockTauri({ get_waveform: [] });
    state.set(snapshot());
    const t = (st: string) => ({ state: st, positionSeconds: 5, durationSeconds: 90 });
    transport.set({ pads: [t('playing'), t('stopped'), t('empty'), t('stopped'), t('stopped')], remainingSeconds: 0, formattedRemaining: '00:00', urgency: 'normal', activeVoices: 1 } as never);
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    expect(document.querySelector('[data-pad="0"]')!.classList.contains('playing')).toBe(true);
    expect(document.querySelector('[data-pad="2"]')!.classList.contains('empty')).toBe(true);
    transport.update((x) => ({ ...x!, pads: x!.pads.slice(0, 2) })); // stale snapshot from another bank
    flushSync();
    expect(document.querySelector('[data-pad="0"]')!.classList.contains('playing')).toBe(false);
  });

  it('dropped_file_assigns_to_tile_under_pointer_and_rejects_other_types', async () => {
    const tauri = mockTauri({ get_waveform: [] });
    state.set(snapshot());
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    document.elementFromPoint = () => document.querySelector('[data-pad="1"] .hit');
    await tauri.emit('file_drop', { paths: ['/x/clip.WAV'], x: 5, y: 5 });
    await vi.waitFor(() => expect(tauri.lastArgs('assign_file')).toEqual({ i: 1, path: '/x/clip.WAV' }));
    await tauri.emit('file_drop', { paths: ['/x/notes.txt'], x: 5, y: 5 });
    await vi.waitFor(() => expect(tauri.calls.filter((c) => c.cmd === 'assign_file')).toHaveLength(1));
    expect(get(notices).map((n) => n.text)).toContain('Unsupported file type: notes.txt');
  });
});
