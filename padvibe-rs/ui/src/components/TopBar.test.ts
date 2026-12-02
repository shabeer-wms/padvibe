import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { mockTauri } from '../test/mockTauri';
import { initialBroadcast } from '../dev/demoBroadcast';
import { broadcast, state } from '../lib/stores';
import type { BroadcastView, EngineView, StateSnapshot } from '../lib/types';
import TopBar from './TopBar.svelte';

let comp: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
  state.set(null);
  broadcast.set(null);
  delete (window as unknown as { __padvibeDemo?: unknown }).__padvibeDemo;
});

function bar(engine: EngineView, demo: boolean) {
  mockTauri();
  if (demo) (window as unknown as { __padvibeDemo: unknown }).__padvibeDemo = {};
  state.set({ banks: [], activeBank: 0, settings: {}, engine } as unknown as StateSnapshot);
  comp = mount(TopBar, { target: document.body, props: { ontogglemixer() {} } });
  flushSync();
  return document.querySelector<HTMLElement>('.status')!;
}
const ready: EngineView = { status: 'ready', message: null, sampleRate: 48000, deviceName: 'X' };

describe('TopBar engine chip', () => {
  it('in_the_browser_demo_it_says_demo_sample_data_in_amber_with_a_tooltip', () => {
    const chip = bar(ready, true);
    expect(chip.textContent).toContain('Demo · sample data');
    expect(chip.textContent).not.toContain('Engine');
    expect(chip.classList.contains('amber')).toBe(true);
    expect(chip.getAttribute('title')).toBe('No audio engine: sample data only');
  });

  it('with_the_real_core_ready_starting_and_error_are_unchanged', () => {
    expect(bar(ready, false).textContent).toContain('Engine ready');
    unmount(comp!);
    const starting = bar({ status: 'starting', message: 'Opening X…', sampleRate: null, deviceName: null }, false);
    expect(starting.textContent).toContain('Engine starting…');
    expect(starting.classList.contains('amber')).toBe(true);
    expect(starting.getAttribute('title')).toBe('Opening X…');
    unmount(comp!);
    const err = bar({ status: 'error', message: 'No device', sampleRate: null, deviceName: null }, false);
    expect(err.textContent).toContain('Engine error');
    expect(err.classList.contains('red')).toBe(true);
  });
});

describe('TopBar broadcast chip', () => {
  const chip = () => document.querySelector<HTMLButtonElement>('.onair')!;
  const show = (b: Partial<BroadcastView> | null) => {
    broadcast.set(b ? { ...initialBroadcast(), ...b } : null);
    flushSync();
    return chip();
  };

  it('says_off_air_connecting_live_with_listeners_and_reconnecting', () => {
    bar(ready, false);
    expect(show(null).textContent).toBe('Off air');
    expect(chip().classList.contains('off')).toBe(true);
    expect(show({ state: 'connecting' }).textContent).toBe('Connecting…');
    expect(chip().classList.contains('amber')).toBe(true);
    expect(show({ state: 'live', listeners: 12 }).textContent).toBe('LIVE · 12');
    expect(chip().classList.contains('live')).toBe(true);
    expect(chip().getAttribute('aria-label')).toBe('Broadcast: LIVE · 12');
    expect(show({ state: 'live', listeners: null }).textContent).toBe('LIVE');
    expect(show({ state: 'reconnecting' }).textContent).toBe('Reconnecting…');
    expect(show({ state: 'idle' }).textContent).toBe('Off air');
  });

  it('opens_the_broadcast_window', async () => {
    const t = mockTauri();
    state.set({ banks: [], activeBank: 0, settings: {}, engine: ready } as unknown as StateSnapshot);
    comp = mount(TopBar, { target: document.body, props: { ontogglemixer() {} } });
    flushSync();
    chip().click();
    await vi.waitFor(() => expect(t.lastArgs('open_window')).toEqual({ name: 'broadcast' }));
  });
});

describe('TopBar recording', () => {
  it('shows_rec_and_the_elapsed_time_on_the_broadcast_chip_while_recording', () => {
    bar(ready, false);
    const record = { ...initialBroadcast().record!, recording: true, elapsedS: 75 };
    broadcast.set({ ...initialBroadcast(), record });
    flushSync();
    const chip = document.querySelector<HTMLElement>('.onair')!;
    expect(chip.textContent).toContain('REC 0:01:15');
    expect(chip.getAttribute('aria-label')).toBe('Broadcast: Off air, recording');
    broadcast.set({ ...initialBroadcast(), record: { ...record, recording: false } });
    flushSync();
    expect(chip.textContent).not.toContain('REC');
  });
});
