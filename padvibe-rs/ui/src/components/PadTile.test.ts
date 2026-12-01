import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { mockTauri } from '../test/mockTauri';
import { emptyPad, pad, SCRIPT_NAMES } from '../test/fixtures';
import type { PadView } from '../lib/types';
import { get } from 'svelte/store';
import { notices } from '../lib/stores';
import PadTile from './PadTile.svelte';

let comp: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
});

function tile(p: PadView, index = 3) {
  mockTauri({ get_waveform: [] });
  comp = mount(PadTile, { target: document.body, props: { pad: p, index } });
  flushSync();
  return document.body.querySelector<HTMLElement>('[data-pad]')!;
}
const q = <T extends Element = HTMLElement>(sel: string) => document.body.querySelector<T>(sel);

describe('PadTile', () => {
  it('tile_renders_empty_stopped_starting_playing_states', () => {
    let t = tile(emptyPad());
    expect(t.classList.contains('empty')).toBe(true);
    expect(t.textContent).toContain('Assign sample');
    expect(q('.hit')!.getAttribute('aria-label')).toMatch(/assign/i);
    unmount(comp!);

    t = tile(pad());
    expect(t.classList.contains('stopped')).toBe(true);
    expect(q('.glyph.play')).not.toBeNull();
    expect(q('.time')!.textContent).toBe('1:30');
    unmount(comp!);

    t = tile(pad({ state: 'starting' }));
    expect(t.classList.contains('starting')).toBe(true);
    expect(q('.glyph.play.pulse')).not.toBeNull();
    unmount(comp!);

    t = tile(pad({ state: 'playing', positionSeconds: 42, keyboardShortcut: 'w', isLooping: true }));
    expect(t.classList.contains('playing')).toBe(true);
    expect(q('.glyph.pause')).not.toBeNull();
    expect(q('.time')!.textContent).toBe('0:42 / 1:30');
    expect(q('.key')!.textContent).toBe('W');
    expect(q('.loop')).not.toBeNull();
    expect(q<HTMLElement>('.progress')!.style.width).toBe('47%');
    unmount(comp!);

    t = tile(pad({ state: 'paused', positionSeconds: 30 }));
    expect(t.classList.contains('paused')).toBe(true);
    expect(q('.glyph.play')).not.toBeNull();
    expect(q('.time')!.textContent).toBe('0:30 / 1:30');
  });

  it('tile_name_uses_dir_auto_and_truncates', () => {
    for (const name of SCRIPT_NAMES) {
      tile(pad({ name }));
      const el = q('.name')!;
      expect(el.getAttribute('dir')).toBe('auto');
      expect(el.textContent).toBe(name);
      unmount(comp!);
    }
  });

  it('tile_click_calls_play_pad_and_right_click_opens_menu', async () => {
    const tauri = mockTauri({ get_waveform: [] });
    comp = mount(PadTile, { target: document.body, props: { pad: pad(), index: 3 } });
    flushSync();
    q('.hit')!.click();
    await vi.waitFor(() => expect(tauri.lastArgs('play_pad')).toEqual({ i: 3 }));

    expect(q('[role=menu]')).toBeNull();
    q('[data-pad]')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 10, clientY: 10 }));
    flushSync();
    const items = [...document.body.querySelectorAll('[role=menuitem]')].map((e) => e.textContent?.trim());
    expect(items).toEqual(['Replace file', 'Rename', 'Pad settings', 'Clear pad']);
  });

  it('tile_hover_reveals_seek_and_skip_buttons', async () => {
    const tauri = mockTauri({ get_waveform: [] });
    comp = mount(PadTile, { target: document.body, props: { pad: pad({ state: 'playing', positionSeconds: 10 }), index: 2 } });
    flushSync();
    expect(q('.extras')).toBeNull();
    q('[data-pad]')!.dispatchEvent(new MouseEvent('mouseenter'));
    flushSync();
    expect(q('.extras')).not.toBeNull();
    for (const [label, cmd, args] of [
      ['Restart', 'restart_pad', { i: 2 }],
      ['Back 5 seconds', 'skip_pad', { i: 2, seconds: -5 }],
      ['Forward 5 seconds', 'skip_pad', { i: 2, seconds: 5 }],
      ['Stop', 'stop_pad', { i: 2 }],
    ] as const) {
      document.body.querySelector<HTMLElement>(`[aria-label="${label}"]`)!.click();
      await vi.waitFor(() => expect(tauri.lastArgs(cmd)).toEqual(args));
    }
    expect(tauri.calls.some((c) => c.cmd === 'play_pad')).toBe(false); // buttons must not toggle play
    const seek = q<HTMLInputElement>('input[type=range]')!;
    seek.value = '250';
    seek.dispatchEvent(new Event('input', { bubbles: true }));
    seek.dispatchEvent(new Event('change', { bubbles: true }));
    await vi.waitFor(() => expect(tauri.lastArgs('seek_pad')).toEqual({ i: 2, fraction: 0.25 }));
    q('[data-pad]')!.dispatchEvent(new MouseEvent('mouseleave'));
    flushSync();
    expect(q('.extras')).toBeNull();
  });

  it('empty_tile_has_no_extras', () => {
    tile(emptyPad());
    q('[data-pad]')!.dispatchEvent(new MouseEvent('mouseenter'));
    flushSync();
    expect(q('.extras')).toBeNull();
  });

  it('inline_rename_enter_saves_empty_cancels', async () => {
    const tauri = mockTauri({ get_waveform: [] });
    comp = mount(PadTile, { target: document.body, props: { pad: pad(), index: 5 } });
    flushSync();
    const rename = async () => {
      q('[data-pad]')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true }));
      flushSync();
      [...document.body.querySelectorAll<HTMLElement>('[role=menuitem]')].find((e) => e.textContent?.trim() === 'Rename')!.click();
      flushSync();
      return q<HTMLInputElement>('input.rename')!;
    };
    let input = await rename();
    expect(input.getAttribute('dir')).toBe('auto');
    input.value = '  സ്വാഗതം ';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    flushSync();
    await vi.waitFor(() => expect(tauri.lastArgs('rename_pad')).toEqual({ i: 5, name: 'സ്വാഗതം' }));
    expect(q('input.rename')).toBeNull();

    const before = tauri.calls.length;
    input = await rename();
    input.value = '   ';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    flushSync();
    expect(q('input.rename')).toBeNull();
    expect(tauri.calls.length).toBe(before);

    input = await rename();
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    flushSync();
    expect(q('input.rename')).toBeNull();
    expect(tauri.calls.length).toBe(before);
  });

  it('ime_enter_in_the_rename_input_does_not_commit', async () => {
    const tauri = mockTauri({ get_waveform: [] });
    comp = mount(PadTile, { target: document.body, props: { pad: pad(), index: 5 } });
    flushSync();
    q('[data-pad]')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true }));
    flushSync();
    [...document.body.querySelectorAll<HTMLElement>('[role=menuitem]')].find((e) => e.textContent?.trim() === 'Rename')!.click();
    flushSync();
    const input = q<HTMLInputElement>('input.rename')!;
    input.value = 'സ്വാ';
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true }));
    const legacy = new KeyboardEvent('keydown', { key: 'Process', bubbles: true });
    Object.defineProperty(legacy, 'keyCode', { value: 229 });
    input.dispatchEvent(legacy);
    flushSync();
    expect(q('input.rename')).not.toBeNull();
    expect(tauri.calls.some((c) => c.cmd === 'rename_pad')).toBe(false);
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await vi.waitFor(() => expect(tauri.lastArgs('rename_pad')).toEqual({ i: 5, name: 'സ്വാ' }));
  });

  it('a_failing_file_picker_shows_a_toast', async () => {
    mockTauri({ 'plugin:dialog|open': () => { throw new Error('dialog unavailable'); } });
    notices.set([]);
    comp = mount(PadTile, { target: document.body, props: { pad: emptyPad(), index: 1 } });
    flushSync();
    q('.hit')!.click();
    await vi.waitFor(() => expect(get(notices).map((n) => n.text)).toEqual(['dialog unavailable']));
  });

  it('only_keyboard_focus_keeps_the_extras_open', () => {
    tile(pad({ state: 'playing' }));
    const hit = q<HTMLElement>('.hit')!;
    const fire = (visible: boolean) => {
      const spy = vi.spyOn(hit, 'matches').mockImplementation((s: string) => s === ':focus-visible' && visible);
      hit.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
      spy.mockRestore();
      flushSync();
    };
    fire(false); // mouse-clicked
    expect(q('.extras')).toBeNull();
    fire(true); // tabbed to
    expect(q('.extras')).not.toBeNull();
  });
});
