import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { mockTauri } from './test/mockTauri';
import { pad } from './test/fixtures';
import { state, transport } from './lib/stores';
import type { StateSnapshot } from './lib/types';
import App from './App.svelte';

let comp: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
  state.set(null);
  transport.set(null);
});

function app(padState: 'stopped' | 'playing' = 'stopped') {
  const t = mockTauri({ get_waveform: [] });
  state.set({
    banks: [{ id: 'b', name: 'Main', pads: [pad({ keyboardShortcut: 'Q', state: padState, positionSeconds: 10 })] }],
    activeBank: 0, faders: [], masterVolume: 1,
    settings: { gridColumns: 5 }, engine: { status: 'ready' },
  } as unknown as StateSnapshot);
  comp = mount(App, { target: document.body });
  flushSync();
  return t;
}
const press = (el: Element, init: KeyboardEventInit) =>
  el.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, ...init }));

describe('App keyboard wiring', () => {
  it('space_and_pad_keys_still_work_while_the_seek_slider_has_focus', async () => {
    const t = app();
    const seek = document.querySelector<HTMLElement>('[role=slider][aria-label=Seek]')!;
    seek.focus();
    press(seek, { key: ' ' });
    await vi.waitFor(() => expect(t.calls.some((c) => c.cmd === 'stop_all')).toBe(true));
    press(seek, { key: 'q' });
    await vi.waitFor(() => expect(t.lastArgs('play_pad')).toEqual({ i: 0 }));
  });

  it('keys_are_ignored_while_typing_in_a_text_field', () => {
    const t = app();
    const input = document.body.appendChild(document.createElement('input'));
    input.focus();
    press(input, { key: ' ' });
    press(input, { key: 'q' });
    expect(t.calls.some((c) => c.cmd === 'stop_all' || c.cmd === 'play_pad')).toBe(false);
  });

  it('the_mixer_drawer_toggle_reports_expanded_and_escape_closes_it', () => {
    app();
    const toggle = document.querySelector<HTMLElement>('[aria-label="Toggle mixer"]')!;
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    toggle.click();
    flushSync();
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    expect(document.querySelector('aside')!.classList.contains('open')).toBe(true);
    press(document.body, { key: 'Escape' });
    flushSync();
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    expect(document.querySelector('aside')!.classList.contains('open')).toBe(false);
  });

  describe('Space and Enter on a focused control', () => {
    const stopAlls = (t: ReturnType<typeof mockTauri>) => t.calls.filter((c) => c.cmd === 'stop_all').length;
    const space = (el: Element, key = ' ') => {
      const e = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true });
      el.dispatchEvent(e);
      return e;
    };

    it.each(['Restart', 'Back 5 seconds', 'Forward 5 seconds', 'Stop'])('Space on the %s transport button is left to the button', (label) => {
      const t = app('playing');
      const b = document.querySelector<HTMLElement>(`.cluster [aria-label="${label}"]`)!;
      b.focus();
      const e = space(b);
      expect(stopAlls(t)).toBe(0);
      expect(e.defaultPrevented).toBe(false); // the browser can still click it
      space(b, 'Enter');
      expect(stopAlls(t)).toBe(0);
    });

    it('Space on the Add pad tile is left to the button', () => {
      const t = app();
      const add = document.querySelector<HTMLElement>('[aria-label="Add pad"]')!;
      add.focus();
      expect(space(add).defaultPrevented).toBe(false);
      expect(stopAlls(t)).toBe(0);
    });

    it('Space on a pad tile, or anywhere else, still stops everything', async () => {
      const t = app();
      space(document.querySelector('.hit')!);
      space(document.body);
      await vi.waitFor(() => expect(stopAlls(t)).toBe(2));
    });

    it('a pad key still plays from a focused transport button', async () => {
      const t = app('playing');
      const b = document.querySelector<HTMLElement>('.cluster [aria-label="Stop"]')!;
      b.focus();
      b.dispatchEvent(new KeyboardEvent('keydown', { key: 'q', bubbles: true }));
      await vi.waitFor(() => expect(t.lastArgs('play_pad')).toEqual({ i: 0 }));
    });
  });
});
