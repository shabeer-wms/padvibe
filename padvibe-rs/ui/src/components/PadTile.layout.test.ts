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

  it('221 px is still position only, 222 px has room for position / total beside the full pill', () => {
    tileAt(221, { state: 'playing', positionSeconds: 42 });
    expect(time()).toBe('0:42');
    expect(buttons()).toHaveLength(4);
    unmount(comp!);
    tileAt(222, { state: 'playing', positionSeconds: 42 });
    expect(time()).toBe('0:42 / 1:30');
    expect(buttons()).toHaveLength(4);
  });

  it('149 px: only restart and stop', () => {
    tileAt(149, { state: 'playing', positionSeconds: 42 });
    expect(buttons()).toEqual(['Restart', 'Stop']);
    expect(time()).toBe('0:42');
  });

  it('a ten-minute position at 176 px gives up the middle buttons rather than clip the time', () => {
    tileAt(176, { state: 'playing', positionSeconds: 600, durationSeconds: 3725 });
    expect(time()).toBe('10:00');
    expect(buttons()).toEqual(['Restart', 'Stop']);
  });

  it('the row is invisible until the tile has been measured', () => {
    mockTauri({ get_waveform: [] });
    tileWidth = 0;
    comp = mount(PadTile, { target: document.body, props: { pad: pad({ state: 'playing' }), index: 0 } });
    flushSync();
    expect(document.body.querySelector('.bottom')!.classList.contains('unmeasured')).toBe(true);
    tileWidth = 176;
    notify!([{ target: document.body.querySelector('.tile')! }]);
    flushSync();
    expect(document.body.querySelector('.bottom')!.classList.contains('unmeasured')).toBe(false);
  });

  it('the layout constants reach the stylesheet as custom properties', () => {
    const el = tileAt(176, { state: 'playing' }) as HTMLElement;
    expect([el.style.getPropertyValue('--pad-x'), el.style.getPropertyValue('--gap'), el.style.getPropertyValue('--btn')]).toEqual(['11px', '6px', '24px']);
    expect(document.body.querySelector('.glyph')!.getAttribute('width')).toBe('12');
  });

  it.each([['1:30', 90, 4], ['10:00', 600, 2], ['99:59', 5999, 2], ['62:05', 3725, 2]])(
    'a stopped tile at 176 px shows its total %s with or without the pill, unchanged on hover',
    (text, seconds, hoverButtons) => {
      const el = tileAt(176, { state: 'stopped', durationSeconds: seconds });
      expect(time()).toBe(text);
      expect(buttons()).toHaveLength(0);
      el.dispatchEvent(new MouseEvent('mouseenter'));
      flushSync();
      expect(buttons()).toHaveLength(hoverButtons);
      expect(time()).toBe(text);
    },
  );
});
