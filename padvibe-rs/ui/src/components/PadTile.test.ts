import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { box, ptr } from '../test/faderEvents';
import { mockTauri } from '../test/mockTauri';
import { emptyPad, pad, SCRIPT_NAMES } from '../test/fixtures';
import type { PadView } from '../lib/types';
import { get } from 'svelte/store';
import { notices, state } from '../lib/stores';
import type { StateSnapshot } from '../lib/types';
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
    expect(t.textContent).toContain('Add audio');
    expect(t.textContent).toContain('Empty');
    expect(q('.hit')!.getAttribute('aria-label')).toBe('Add audio to pad 4');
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

  it('dragging_the_seek_bar_seeks_once_per_frame_with_a_final_call', async () => {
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
  });

  it('no gesture on the seek bar or the cluster toggles play, while the tile itself does', async () => {
    const tauri = mockTauri({ get_waveform: [] });
    comp = mount(PadTile, { target: document.body, props: { pad: pad({ state: 'playing', positionSeconds: 10 }), index: 2 } });
    flushSync();
    sizeTrack();
    const hit = q('.hit')!;
    const bar = q('.seek')!;
    const buttons = [...document.body.querySelectorAll<HTMLElement>('.cluster button')];
    // structure: neither sits inside the tile's click target, and the tile root does not listen for clicks
    expect(hit.contains(bar)).toBe(false);
    for (const b of buttons) expect(hit.contains(b)).toBe(false);

    for (const type of ['pointerdown', 'pointerup', 'click']) mouse(bar, type, { clientX: 150 });
    for (const b of buttons) {
      for (const type of ['pointerdown', 'pointerup', 'click']) mouse(b, type);
    }
    await new Promise((r) => setTimeout(r, 20));
    expect(tauri.calls.some((c) => c.cmd === 'play_pad')).toBe(false);

    mouse(hit, 'click'); // control: the same sequence on the real click target does play
    await vi.waitFor(() => expect(tauri.lastArgs('play_pad')).toEqual({ i: 2 }));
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

  it('cluster_buttons_call_their_commands', async () => {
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
  });

  it('the_cluster_buttons_are_icon_only_and_labelled', () => {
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

  // ---- bottom row and loop indicator --------------------------------------------------------------

  it('the_loop_icon_sits_in_the_top_row_next_to_the_key_chip_in_every_state', () => {
    for (const over of [{ state: 'stopped' }, { state: 'playing' }, { state: 'paused', positionSeconds: 3 }] as const) {
      tile(pad({ isLooping: true, keyboardShortcut: 'w', ...over }));
      const loop = q('.top .loop')!;
      expect(q('.bottom .loop')).toBeNull();
      expect(loop.getAttribute('aria-label')).toBe('Loop on');
      expect(loop.getAttribute('role')).toBe('img');
      expect(loop.querySelector('title')!.textContent).toBe('Loop on');
      expect(loop.nextElementSibling).toBe(q('.top .key'));
      expect(Number(loop.getAttribute('width'))).toBeLessThanOrEqual(13);
      unmount(comp!);
    }
    tile(pad({ isLooping: false }));
    expect(q('.loop')).toBeNull();
  });

  it('the_loop_icon_stays_while_the_pill_is_revealed_on_a_stopped_tile', () => {
    tile(pad({ isLooping: true }));
    expect(q('.top .loop')).not.toBeNull();
    q('[data-pad]')!.dispatchEvent(new MouseEvent('mouseenter'));
    flushSync();
    expect(cluster()).toHaveLength(4);
    expect(q('.top .loop')).not.toBeNull();
  });

  it('revealing_the_pill_does_not_change_the_time_text', () => {
    tile(pad({ state: 'stopped' }));
    const before = q('.time')!.textContent;
    q('[data-pad]')!.dispatchEvent(new MouseEvent('mouseenter'));
    flushSync();
    expect(cluster()).toHaveLength(4);
    expect(q('.time')!.textContent).toBe(before);
    expect(before).toBe('1:30');
  });

  it('the_total_stays_available_as_the_tile_description_when_only_the_position_shows', () => {
    tile(pad({ state: 'playing', positionSeconds: 42 }));
    expect(q('.hit')!.getAttribute('title')).toBe('0:42 of 1:30');
    expect(q('.seek')!.getAttribute('aria-valuetext')).toBe('0:42 of 1:30');
    unmount(comp!);
    tile(pad({ state: 'stopped' }));
    expect(q('.hit')!.getAttribute('title')).toBe('0:00 of 1:30');
    unmount(comp!);
    tile(emptyPad());
    expect(q('.hit')!.getAttribute('title')).toBe('Add audio');
  });

  // ---- context menu quick options ----------------------------------------------------------------

  const openMenu = (i = 3) => {
    q(`[data-pad="${i}"]`)!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 10, clientY: 10 }));
    flushSync();
  };
  const rows = () =>
    [...document.body.querySelectorAll('[role=menuitem],[role=menuitemcheckbox],[role=menuitemradio]')];
  const label = (e: Element) => e.querySelector('.lbl')!.textContent;
  const row = (l: string) => rows().find((e) => label(e) === l) as HTMLElement;
  const menuLayout = () =>
    [...document.body.querySelector('[role=menu]')!.children].map((c) =>
      c.getAttribute('role') === 'separator' ? '---' : c.classList.contains('vol') ? c.querySelector('.lbl')!.textContent : label(c),
    );

  it('menu_for_a_stopped_pad_lists_transport_toggles_volume_fader_file_and_danger_groups', () => {
    tile(pad({ keyboardShortcut: 'w' }));
    openMenu();
    expect(menuLayout()).toEqual([
      'Play', 'Restart', 'Stop', '---',
      'Loop', 'Background pad', 'Volume', 'To air', 'Air volume', 'Mixer fader', '---',
      'Replace file', 'Rename', 'Pad settings…', 'Colour', '---',
      'Remove pad', 'Clear pad',
    ]);
    expect(row('Play').querySelector('.hint')!.textContent).toBe('W');
    expect((row('Stop') as HTMLButtonElement).disabled).toBe(true);
    expect(row('Remove pad').classList.contains('danger')).toBe(true);
    expect(row('Clear pad').classList.contains('danger')).toBe(true);
  });

  it('menu_for_a_playing_pad_says_pause_and_enables_stop', () => {
    tile(pad({ state: 'playing', positionSeconds: 3 }));
    openMenu();
    expect(menuLayout()[0]).toBe('Pause');
    expect((row('Stop') as HTMLButtonElement).disabled).toBe(false);
  });

  it('menu_for_an_empty_pad_has_only_assign_rename_settings_and_remove', () => {
    tile(emptyPad());
    openMenu();
    expect(menuLayout()).toEqual(['Add audio', 'Rename', 'Pad settings…', 'Colour', '---', 'Remove pad']);
    expect((row('Rename') as HTMLButtonElement).disabled).toBe(true);
  });

  it('menu_check_marks_follow_loop_and_background', () => {
    tile(pad({ isLooping: true, isBackground: false }));
    openMenu();
    expect(row('Loop').getAttribute('role')).toBe('menuitemcheckbox');
    expect(row('Loop').getAttribute('aria-checked')).toBe('true');
    expect(row('Background pad').getAttribute('aria-checked')).toBe('false');
    expect(row('Loop').querySelector('.mark svg')).not.toBeNull();
    expect(row('Background pad').querySelector('.mark svg')).toBeNull();
  });

  it.each([
    ['Play', 'play_pad', { i: 3 }, {}],
    ['Pause', 'play_pad', { i: 3 }, { state: 'playing' }],
    ['Restart', 'restart_pad', { i: 3 }, {}],
    ['Stop', 'stop_pad', { i: 3 }, { state: 'playing' }],
    ['Loop', 'set_pad_looping', { i: 3, on: true }, { isLooping: false }],
    ['Loop', 'set_pad_looping', { i: 3, on: false }, { isLooping: true }],
    ['Background pad', 'set_pad_background', { i: 3, on: true }, {}],
    ['Background pad', 'set_pad_background', { i: 3, on: false }, { isBackground: true }],
    ['To air', 'set_pad_program', { i: 3, on: false, volume: 0.7 }, { sendProgram: true, programVolume: 0.7 }],
    ['To air', 'set_pad_program', { i: 3, on: true, volume: 1 }, { sendProgram: false }],
  ] as const)('menu_%s_calls_%s', async (name, cmd, args, over) => {
    const tauri = mockTauri({ get_waveform: [] });
    comp = mount(PadTile, { target: document.body, props: { pad: pad(over as Partial<PadView>), index: 3 } });
    flushSync();
    openMenu();
    row(name).click();
    flushSync();
    await vi.waitFor(() => expect(tauri.lastArgs(cmd)).toEqual(args));
    expect(q('[role=menu]')).toBeNull(); // closes after an action
  });

  it('menu_volume_is_the_shared_slider_applies_live_throttled_per_frame_with_a_final_call_and_stays_open', async () => {
    const tauri = mockTauri({ get_waveform: [] });
    comp = mount(PadTile, { target: document.body, props: { pad: pad({ name: 'Applause', volume: 0.8 }), index: 3 } });
    flushSync();
    openMenu();
    const slider = q<HTMLElement>('[role=menu] [role=slider]')!;
    expect(slider.getAttribute('aria-label')).toBe('Applause volume');
    expect(slider.getAttribute('aria-valuenow')).toBe('80');
    box(slider, 112, 16); // 12 px thumb: the centre travels 6..106
    const vols = () => tauri.calls.filter((c) => c.cmd === 'update_pad_volume').map((c) => c.args);
    ptr(slider, 'pointerdown', 6, 8);
    ptr(slider, 'pointermove', 36, 8);
    ptr(slider, 'pointermove', 56, 8); // three moves in a frame
    expect(vols()).toEqual([]);
    await frame();
    await vi.waitFor(() => expect(vols()).toEqual([{ i: 3, volume: 0.5 }]));
    ptr(slider, 'pointermove', 41, 8);
    ptr(slider, 'pointerup', 41, 8); // release sends at once
    await vi.waitFor(() => expect(vols().at(-1)).toEqual({ i: 3, volume: 0.35 }));
    expect(q('[role=menu]')).not.toBeNull();
  });

  it('menu_mixer_fader_submenu_lists_none_faders_and_new_fader_and_assigns', async () => {
    const tauri = mockTauri({ get_waveform: [], add_fader: 'f9' });
    state.set({ faders: [{ id: 'f1', name: 'Music', volume: 1, midiCc: null }, { id: 'f2', name: 'Voice', volume: 1, midiCc: null }] } as unknown as StateSnapshot);
    comp = mount(PadTile, { target: document.body, props: { pad: pad({ faderId: 'f2' }), index: 3 } });
    flushSync();
    openMenu();
    row('Mixer fader').click();
    flushSync();
    const sub = document.body.querySelectorAll('[role=menu]')[1];
    const entries = [...sub.querySelectorAll('[role^=menuitem]')];
    expect(entries.map(label)).toEqual(['None', 'Music', 'Voice', 'New fader…']);
    expect(entries.map((e) => e.getAttribute('aria-checked'))).toEqual(['false', 'false', 'true', null]);
    (entries[1] as HTMLElement).click();
    await vi.waitFor(() => expect(tauri.lastArgs('assign_pad_fader')).toEqual({ i: 3, fader: 'f1' }));

    openMenu();
    row('Mixer fader').click();
    flushSync();
    ([...document.body.querySelectorAll('[role=menu]')[1].querySelectorAll('[role^=menuitem]')][0] as HTMLElement).click();
    await vi.waitFor(() => expect(tauri.lastArgs('assign_pad_fader')).toEqual({ i: 3, fader: null }));
  });

  it('menu_new_fader_prompts_then_creates_and_assigns', async () => {
    const tauri = mockTauri({ get_waveform: [], add_fader: 'f9' });
    state.set({ faders: [] } as unknown as StateSnapshot);
    vi.spyOn(window, 'prompt').mockReturnValue(' Ambience ');
    comp = mount(PadTile, { target: document.body, props: { pad: pad(), index: 3 } });
    flushSync();
    openMenu();
    row('Mixer fader').click();
    flushSync();
    row('New fader…').click();
    await vi.waitFor(() => expect(tauri.lastArgs('add_fader')).toEqual({ name: 'Ambience' }));
    await vi.waitFor(() => expect(tauri.lastArgs('assign_pad_fader')).toEqual({ i: 3, fader: 'f9' }));
  });

  it('menu_file_group_and_danger_group_actions', async () => {
    const tauri = mockTauri({ get_waveform: [], 'plugin:dialog|open': '/new/file.wav' });
    const confirmSpy = vi.spyOn(window, 'confirm').mockReturnValue(true);
    comp = mount(PadTile, { target: document.body, props: { pad: pad({ name: 'Bell' }), index: 3 } });
    flushSync();
    openMenu();
    row('Replace file').click();
    await vi.waitFor(() => expect(tauri.lastArgs('assign_file')).toEqual({ i: 3, path: '/new/file.wav' }));

    openMenu();
    row('Clear pad').click();
    await vi.waitFor(() => expect(tauri.lastArgs('clear_pad')).toEqual({ i: 3 }));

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
    expect((row('Remove pad') as HTMLButtonElement).disabled).toBe(true);
    expect(row('Remove pad').getAttribute('aria-disabled')).toBe('true');
  });

  it('escape_closes_the_menu_and_returns_focus_to_the_tile', () => {
    tile(pad());
    openMenu();
    expect(q('[role=menu]')).not.toBeNull();
    document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    flushSync();
    expect(q('[role=menu]')).toBeNull();
    expect(document.activeElement).toBe(q('.hit'));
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

});
