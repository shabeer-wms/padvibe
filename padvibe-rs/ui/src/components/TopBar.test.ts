import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it } from 'vitest';
import { mockTauri } from '../test/mockTauri';
import { state } from '../lib/stores';
import type { EngineView, StateSnapshot } from '../lib/types';
import TopBar from './TopBar.svelte';

let comp: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
  state.set(null);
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
