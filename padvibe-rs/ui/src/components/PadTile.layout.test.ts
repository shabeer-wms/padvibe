import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it } from 'vitest';
import { mockTauri } from '../test/mockTauri';
import { pad } from '../test/fixtures';
import type { PadView } from '../lib/types';
import PadTile from './PadTile.svelte';

// jsdom has no layout. Svelte's `bind:clientWidth` listens through one ResizeObserver, so install a
// recording one before the first mount, serve a width from `clientWidth` and fire the callback.
let notify: ((entries: unknown[]) => void) | undefined;
globalThis.ResizeObserver = class {
  constructor(cb: (entries: unknown[]) => void) {
    notify = cb;
  }
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;
let tileWidth = 0;
Object.defineProperty(HTMLElement.prototype, 'clientWidth', {
  configurable: true,
  get(this: HTMLElement) {
    return this.classList.contains('tile') ? tileWidth : 0;
  },
});

let comp: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
});

function tileAt(width: number, over: Partial<PadView>) {
  mockTauri({ get_waveform: [] });
  tileWidth = width;
  comp = mount(PadTile, { target: document.body, props: { pad: pad(over), index: 0 } });
  flushSync();
  const el = document.body.querySelector('.tile')!;
  notify!([{ target: el }]);
  flushSync();
  return el;
}
const time = () => document.body.querySelector('.time')!.textContent;
const buttons = () => [...document.body.querySelectorAll('.cluster button')].map((b) => b.getAttribute('aria-label'));

describe('PadTile bottom row at real widths', () => {
  it('176 px, playing: the pill and the position, no total', () => {
    tileAt(176, { state: 'playing', positionSeconds: 42, isLooping: true });
    expect(time()).toBe('0:42');
    expect(buttons()).toHaveLength(4);
    expect(document.body.querySelector('.top .loop')).not.toBeNull();
    expect(document.body.querySelector('.hit')!.getAttribute('title')).toBe('0:42 of 1:30');
  });

  it('215 px, playing: position / total next to the full pill', () => {
    tileAt(215, { state: 'playing', positionSeconds: 42 });
    expect(time()).toBe('0:42 / 1:30');
    expect(buttons()).toHaveLength(4);
  });

  it('214 px is still position only', () => {
    tileAt(214, { state: 'paused', positionSeconds: 42 });
    expect(time()).toBe('0:42');
  });

  it('149 px: only restart and stop', () => {
    tileAt(149, { state: 'playing', positionSeconds: 42 });
    expect(buttons()).toEqual(['Restart', 'Stop']);
    expect(time()).toBe('0:42');
  });

  it('a stopped tile shows its total at 176 px, with or without the pill', () => {
    const el = tileAt(176, { state: 'stopped' });
    expect(time()).toBe('1:30');
    expect(buttons()).toHaveLength(0);
    el.dispatchEvent(new MouseEvent('mouseenter'));
    flushSync();
    expect(buttons()).toHaveLength(4);
    expect(time()).toBe('1:30');
  });
});
