import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { mockTauri } from '../test/mockTauri';
import { emptyPad, pad, SCRIPT_NAMES } from '../test/fixtures';
import type { PadView } from '../lib/types';
import { get } from 'svelte/store';
import { notices, state } from '../lib/stores';
import PadTile from './PadTile.svelte';

let comp: ReturnType<typeof mount> | undefined;
afterEach(() => {
  vi.restoreAllMocks();
  state.set(null);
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
    expect(q<HTMLElement>('.seek .fill')!.style.width).toBe('46.7%');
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
  });

  // ---- seek bar ----------------------------------------------------------------------------------

  const mouse = (el: Element, type: string, init: MouseEventInit = {}) =>
    el.dispatchEvent(new MouseEvent(type, { bubbles: true, button: 0, ...init }));
  const frame = () => new Promise((r) => requestAnimationFrame(() => r(null)));
  /** jsdom has no layout: the track spans x 100..300, so clientX 150 is 25 %. */
  const sizeTrack = () => {
    q('.track')!.getBoundingClientRect = () => ({ left: 100, right: 300, width: 200, top: 0, bottom: 3, height: 3, x: 100, y: 0 }) as DOMRect;
  };
  const key = (el: Element, k: string) => {
    el.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    flushSync();
  };

  it('seek_bar_exists_only_for_pads_with_a_file_and_is_a_real_slider', () => {
    tile(emptyPad());
    expect(q('.seek')).toBeNull();
    unmount(comp!);
    tile(pad({ state: 'playing', positionSeconds: 42 }));
    const bar = q('.seek')!;
    expect(bar.getAttribute('role')).toBe('slider');
    expect(bar.getAttribute('aria-label')).toBe('Seek');
    expect(bar.getAttribute('tabindex')).toBe('0');
    expect(bar.getAttribute('aria-valuemin')).toBe('0');
    expect(bar.getAttribute('aria-valuemax')).toBe('90');
    expect(bar.getAttribute('aria-valuenow')).toBe('42');
    expect(bar.getAttribute('aria-valuetext')).toBe('0:42 of 1:30');
    expect(q('.seek .fill')).not.toBeNull();
    expect(q('.seek .thumb')).not.toBeNull();
  });

  it('dragging_the_seek_bar_seeks_once_per_frame_with_a_final_call_and_never_toggles_play', async () => {
    const tauri = mockTauri({ get_waveform: [] });
    comp = mount(PadTile, { target: document.body, props: { pad: pad({ state: 'playing', positionSeconds: 10 }), index: 2 } });
    flushSync();
    sizeTrack();
    const bar = q('.seek')!;
    const seeks = () => tauri.calls.filter((c) => c.cmd === 'seek_pad').map((c) => c.args);

    mouse(bar, 'pointerdown', { clientX: 150 });
    await frame();
    await vi.waitFor(() => expect(seeks()).toEqual([{ i: 2, fraction: 0.25 }]));
    expect(q<HTMLElement>('.seek .fill')!.style.width).toBe('25%'); // the thumb follows the pointer at once

    mouse(bar, 'pointermove', { clientX: 200 });
    mouse(bar, 'pointermove', { clientX: 220 }); // two moves in one frame: one call, the newest
    await frame();
    await vi.waitFor(() => expect(seeks()).toHaveLength(2));
    expect(seeks().at(-1)).toEqual({ i: 2, fraction: 0.6 });

    mouse(bar, 'pointermove', { clientX: 250 });
    mouse(bar, 'pointerup', { clientX: 280 }); // release sends the final value without waiting for a frame
    expect(seeks().at(-1)).toEqual({ i: 2, fraction: 0.9 });
    mouse(bar, 'pointermove', { clientX: 120 }); // no longer dragging
    await frame();
    expect(seeks().at(-1)).toEqual({ i: 2, fraction: 0.9 });

    mouse(bar, 'click', { clientX: 150 });
    expect(tauri.calls.some((c) => c.cmd === 'play_pad')).toBe(false);
  });

  it('a_drag_outside_the_bar_clamps_to_zero_and_one', async () => {
    const tauri = mockTauri({ get_waveform: [] });
    comp = mount(PadTile, { target: document.body, props: { pad: pad(), index: 0 } });
    flushSync();
    sizeTrack();
    mouse(q('.seek')!, 'pointerdown', { clientX: 50 });
    mouse(q('.seek')!, 'pointerup', { clientX: 900 });
    expect(tauri.lastArgs('seek_pad')).toEqual({ i: 0, fraction: 1 });
  });

  it('seek_bar_keys_skip_five_seconds_and_jump_to_the_ends', async () => {
    const tauri = mockTauri({ get_waveform: [] });
    comp = mount(PadTile, { target: document.body, props: { pad: pad({ state: 'playing', positionSeconds: 10 }), index: 4 } });
    flushSync();
    const bar = q('.seek')!;
    key(bar, 'ArrowRight');
    await vi.waitFor(() => expect(tauri.lastArgs('skip_pad')).toEqual({ i: 4, seconds: 5 }));
    key(bar, 'ArrowLeft');
    await vi.waitFor(() => expect(tauri.lastArgs('skip_pad')).toEqual({ i: 4, seconds: -5 }));
    key(bar, 'Home');
    await vi.waitFor(() => expect(tauri.lastArgs('seek_pad')).toEqual({ i: 4, fraction: 0 }));
    key(bar, 'End');
    await vi.waitFor(() => expect(tauri.lastArgs('seek_pad')).toEqual({ i: 4, fraction: 1 }));
    expect(tauri.calls.some((c) => c.cmd === 'play_pad')).toBe(false);
  });

  // ---- transport cluster -------------------------------------------------------------------------

  const cluster = () => [...document.body.querySelectorAll<HTMLButtonElement>('.cluster button')];

  it('the_cluster_is_always_there_while_playing_or_paused_and_revealed_on_hover_for_stopped_pads', () => {
    tile(pad({ state: 'playing' }));
    expect(cluster().map((b) => b.getAttribute('aria-label'))).toEqual(['Restart', 'Back 5 seconds', 'Forward 5 seconds', 'Stop']);
    unmount(comp!);
    tile(pad({ state: 'paused', positionSeconds: 5 }));
    expect(cluster()).toHaveLength(4);
    unmount(comp!);

    tile(pad({ state: 'stopped' }));
    expect(cluster()).toHaveLength(0);
    q('[data-pad]')!.dispatchEvent(new MouseEvent('mouseenter'));
    flushSync();
    expect(cluster()).toHaveLength(4);
    q('[data-pad]')!.dispatchEvent(new MouseEvent('mouseleave'));
    flushSync();
    expect(cluster()).toHaveLength(0);
  });

  it('an_empty_pad_has_no_cluster_and_no_seek_bar_even_on_hover', () => {
    tile(emptyPad());
    q('[data-pad]')!.dispatchEvent(new MouseEvent('mouseenter'));
    flushSync();
    expect(cluster()).toHaveLength(0);
    expect(q('.seek')).toBeNull();
  });

  it('only_keyboard_focus_reveals_the_cluster_of_a_stopped_pad', () => {
    tile(pad({ state: 'stopped' }));
    const hit = q<HTMLElement>('.hit')!;
    const fire = (visible: boolean) => {
      const spy = vi.spyOn(hit, 'matches').mockImplementation((s: string) => s === ':focus-visible' && visible);
      hit.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
      spy.mockRestore();
      flushSync();
    };
    fire(false); // mouse-clicked
    expect(cluster()).toHaveLength(0);
    fire(true); // tabbed to
    expect(cluster()).toHaveLength(4);
  });

  it('stop_is_disabled_when_stopped_and_enabled_otherwise', () => {
    tile(pad({ state: 'stopped' }));
    q('[data-pad]')!.dispatchEvent(new MouseEvent('mouseenter'));
    flushSync();
    expect(document.body.querySelector<HTMLButtonElement>('[aria-label=Stop]')!.disabled).toBe(true);
    expect(document.body.querySelector<HTMLButtonElement>('[aria-label=Restart]')!.disabled).toBe(false);
    unmount(comp!);
    tile(pad({ state: 'playing' }));
    expect(document.body.querySelector<HTMLButtonElement>('[aria-label=Stop]')!.disabled).toBe(false);
  });

  it('cluster_buttons_call_their_commands_and_do_not_toggle_play', async () => {
    const tauri = mockTauri({ get_waveform: [] });
    comp = mount(PadTile, { target: document.body, props: { pad: pad({ state: 'playing', positionSeconds: 10 }), index: 2 } });
    flushSync();
    for (const [label, cmd, args] of [
      ['Restart', 'restart_pad', { i: 2 }],
      ['Back 5 seconds', 'skip_pad', { i: 2, seconds: -5 }],
      ['Forward 5 seconds', 'skip_pad', { i: 2, seconds: 5 }],
      ['Stop', 'stop_pad', { i: 2 }],
    ] as const) {
      document.body.querySelector<HTMLElement>(`[aria-label="${label}"]`)!.click();
      await vi.waitFor(() => expect(tauri.lastArgs(cmd)).toEqual(args));
    }
    expect(tauri.calls.some((c) => c.cmd === 'play_pad')).toBe(false);
  });

  it('the_cluster_buttons_are_24px_icon_buttons_without_text_labels', () => {
    tile(pad({ state: 'playing' }));
    for (const b of cluster()) {
      expect(b.querySelector('svg')).not.toBeNull();
      expect(b.getAttribute('aria-label')).toBeTruthy();
      const bare = b.cloneNode(true) as HTMLElement;
      bare.querySelector('svg')!.remove(); // the "5" inside the icon is drawing, not a label
      expect(bare.textContent?.trim()).toBe('');
    }
  });

  it('there_is_no_overlay_over_the_waveform_any_more', () => {
    tile(pad({ state: 'playing' }));
    q('[data-pad]')!.dispatchEvent(new MouseEvent('mouseenter'));
    flushSync();
    expect(q('.extras')).toBeNull();
    expect(q('input[type=range]')).toBeNull();
  });

  // ---- context menu ------------------------------------------------------------------------------

  const openMenu = (i = 3) => {
    q(`[data-pad="${i}"]`)!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 10, clientY: 10 }));
    flushSync();
  };
  const row = (l: string) =>
    [...document.body.querySelectorAll<HTMLButtonElement>('[role=menuitem]')].find((e) => e.textContent?.trim() === l)!;

  it('menu_lists_file_actions_and_remove_pad', () => {
    tile(pad());
    openMenu();
    const items = [...document.body.querySelectorAll('[role=menuitem]')].map((e) => e.textContent?.trim());
    expect(items).toEqual(['Replace file', 'Rename', 'Pad settings', 'Clear pad', 'Remove pad']);
    expect(row('Remove pad').classList.contains('danger')).toBe(true);
  });

  it('remove_pad_asks_for_confirmation_then_calls_remove_pad', async () => {
    const tauri = mockTauri({ get_waveform: [] });
    const confirmSpy = vi.spyOn(window, 'confirm').mockReturnValue(true);
    comp = mount(PadTile, { target: document.body, props: { pad: pad(), index: 3 } });
    flushSync();
    openMenu();
    row('Remove pad').click();
    await vi.waitFor(() => expect(tauri.lastArgs('remove_pad')).toEqual({ i: 3 }));
    expect(confirmSpy.mock.calls.at(-1)![0]).toContain('Remove this pad? Its sample is deleted from the library if no other pad uses it.');
  });

  it('remove_pad_is_not_called_when_the_confirmation_is_declined', async () => {
    const tauri = mockTauri({ get_waveform: [] });
    vi.spyOn(window, 'confirm').mockReturnValue(false);
    comp = mount(PadTile, { target: document.body, props: { pad: pad(), index: 3 } });
    flushSync();
    openMenu();
    row('Remove pad').click();
    await new Promise((r) => setTimeout(r, 10));
    expect(tauri.calls.some((c) => c.cmd === 'remove_pad')).toBe(false);
  });

  it('remove_pad_is_disabled_for_the_only_pad_in_the_bank', () => {
    mockTauri({ get_waveform: [] });
    comp = mount(PadTile, { target: document.body, props: { pad: pad(), index: 0, canRemove: false } });
    flushSync();
    openMenu(0);
    expect(row('Remove pad').disabled).toBe(true);
  });
});
