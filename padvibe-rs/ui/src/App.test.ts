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

function app() {
  const t = mockTauri({ get_waveform: [] });
  state.set({
    banks: [{ id: 'b', name: 'Main', pads: [pad({ keyboardShortcut: 'Q', state: 'stopped' })] }],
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
    document.querySelector('[data-pad]')!.dispatchEvent(new MouseEvent('mouseenter'));
    flushSync();
    const seek = document.querySelector<HTMLInputElement>('input[type=range][aria-label=Seek]')!;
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
});
