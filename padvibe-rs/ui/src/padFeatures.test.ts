// Pad features (docs/superpowers/specs/2026-12-02-pad-features-design.md): the UI side.
import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import App from './App.svelte';
import BottomBar from './components/BottomBar.svelte';
import DialogHost from './components/dialogs/DialogHost.svelte';
import PadTile from './components/PadTile.svelte';
import General from './components/settings/General.svelte';
import { dialogStack, openPadSettings } from './lib/dialogs';
import { paintColor, paintMode } from './lib/padModes';
import { state, transport } from './lib/stores';
import { DEFAULT_PAD_COLOR, hexToArgb, padColor, PAD_PALETTE, paletteEntries, textOn } from './lib/theme';
import type { PadView, StateSnapshot } from './lib/types';
import { emptyPad, pad } from './test/fixtures';
import { mockTauri } from './test/mockTauri';

const comps: ReturnType<typeof mount>[] = [];
const mountIt = (c: Parameters<typeof mount>[0], props?: Record<string, unknown>) => {
  comps.push(mount(c, { target: document.body, props }));
  flushSync();
};
afterEach(() => {
  comps.splice(0).forEach((c) => unmount(c));
  dialogStack.set([]);
  paintMode.set(false);
  state.set(null);
  transport.set(null);
  document.body.innerHTML = '';
  vi.restoreAllMocks();
});

const snap = (pads: PadView[], over: Partial<StateSnapshot> = {}) =>
  ({
    banks: [
      { id: 'b1', name: 'Main', pads },
      { id: 'b2', name: 'Podcast', pads: [emptyPad()] },
    ],
    activeBank: 0,
    faders: [],
    masterVolume: 1,
    settings: { gridColumns: 5, padRemaining: true, globalHotkeys: false, themeMode: 'dark' },
    engine: { status: 'ready' },
    audioDevices: [],
    midiDevices: [],
    ...over,
  }) as unknown as StateSnapshot;

const q = <T extends Element = HTMLElement>(sel: string) => document.body.querySelector<T>(sel);
const qa = <T extends Element = HTMLElement>(sel: string) => [...document.body.querySelectorAll<T>(sel)];
const byText = (sel: string, text: string) => qa<HTMLElement>(sel).find((e) => e.textContent?.trim() === text)!;
const click = (el: Element, init: MouseEventInit = {}) => {
  el.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, ...init }));
  flushSync();
};
const ptr = (el: Element, type: string, init: PointerEventInit = {}) => {
  el.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, button: 0, pointerId: 1, ...init }));
  flushSync();
};
const key = (type: 'keydown' | 'keyup', init: KeyboardEventInit) => {
  document.body.dispatchEvent(new KeyboardEvent(type, { bubbles: true, cancelable: true, ...init }));
  flushSync();
};

describe('pad colours', () => {
  it('default_pads_get_a_stable_palette_colour_explicit_ones_win', () => {
    expect(padColor(null, 3)).toBe(padColor(DEFAULT_PAD_COLOR, 3));
    expect(new Set(Array.from({ length: 12 }, (_, k) => padColor(null, k))).size).toBe(12);
    expect(padColor(0xff3366cc, 0)).toBe('#3366cc');
    expect(padColor(2, 0)).toBe(PAD_PALETTE[2]);
    expect(hexToArgb('#3366cc')).toBe(0xff3366cc);
    expect(hexToArgb('36c')).toBe(0xff3366cc);
    expect(hexToArgb('nope')).toBeNull();
  });
  it('text_is_white_on_the_palette_and_dark_on_light_custom_colours', () => {
    for (const hex of PAD_PALETTE) expect(textOn(hex)).toBe('#ffffff');
    expect(textOn('#ffee88')).toBe('#111111');
  });
});

describe('PadTile pad features', () => {
  function tile(p: PadView, index = 0, settings = { padRemaining: true }) {
    const t = mockTauri({ get_waveform: [] });
    state.set(snap([p], { settings } as never));
    mountIt(PadTile, { pad: p, index });
    return t;
  }

  it('the_tile_is_filled_with_the_pad_colour', () => {
    tile(pad({ color: 0xff3366cc }));
    const el = q('[data-pad]')!;
    expect(el.style.getPropertyValue('--fill')).toBe('#3366cc');
    expect(el.style.getPropertyValue('--on')).toBe('#ffffff');
  });

  it('remaining_time_counts_down_and_turns_amber_then_red', () => {
    tile(pad({ state: 'playing', positionSeconds: 60, durationSeconds: 90 }));
    expect(q('.time')!.textContent).toBe('-0:30 / 1:30');
    expect(q('.time')!.className).not.toMatch(/warn|critical/);
    comps.splice(0).forEach((c) => unmount(c));
    tile(pad({ state: 'playing', positionSeconds: 81, durationSeconds: 90 }));
    expect(q('.time')!.classList.contains('warn')).toBe(true);
    comps.splice(0).forEach((c) => unmount(c));
    tile(pad({ state: 'playing', positionSeconds: 86, durationSeconds: 90 }));
    expect(q('.time')!.classList.contains('critical')).toBe(true);
    comps.splice(0).forEach((c) => unmount(c));
    tile(pad({ state: 'playing', positionSeconds: 60, durationSeconds: 90 }), 0, { padRemaining: false });
    expect(q('.time')!.textContent).toBe('1:00 / 1:30');
  });

  it('a_stop_all_pad_shows_a_stop_icon_and_triggers', async () => {
    const t = tile(pad({ kind: 'stopAll', path: null, state: 'empty', name: 'Stop all' }), 2);
    expect(q('[data-pad]')!.classList.contains('stopall')).toBe(true);
    expect(q('.stopicon svg')).not.toBeNull();
    expect(q('.seek')).toBeNull();
    click(q('.hit')!);
    await vi.waitFor(() => expect(t.lastArgs('play_pad')).toEqual({ i: 2 }));
  });

  it('shift_click_restarts', async () => {
    const t = tile(pad({ state: 'playing' }), 1);
    click(q('.hit')!, { shiftKey: true });
    await vi.waitFor(() => expect(t.lastArgs('trigger_pad_restart')).toEqual({ i: 1 }));
    expect(t.calls.some((c) => c.cmd === 'play_pad')).toBe(false);
  });

  it('hold_pads_play_on_press_and_release_on_pointer_up', async () => {
    const t = tile(pad({ playMode: 'hold' }), 4);
    const hit = q('.hit')!;
    ptr(hit, 'pointerdown');
    await vi.waitFor(() => expect(t.lastArgs('play_pad')).toEqual({ i: 4 }));
    ptr(hit, 'pointerup');
    click(hit);
    await vi.waitFor(() => expect(t.lastArgs('trigger_release')).toEqual({ i: 4 }));
    expect(t.calls.filter((c) => c.cmd === 'play_pad')).toHaveLength(1);
  });

  it('paint_mode_colours_instead_of_playing', async () => {
    const t = tile(pad(), 0);
    paintMode.set(true);
    paintColor.set(paletteEntries[3].argb);
    flushSync();
    click(q('.hit')!);
    await vi.waitFor(() => expect(t.lastArgs('set_pad_color')).toEqual({ i: 0, color: paletteEntries[3].argb }));
    expect(t.calls.some((c) => c.cmd === 'play_pad')).toBe(false);
  });

  it('colour_submenu_lists_default_and_12_hues_and_sets_argb', async () => {
    const t = tile(pad(), 3);
    q('[data-pad]')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 5, clientY: 5 }));
    flushSync();
    click(byText('[role=menuitem]', 'Colour'));
    const sub = qa('[role=menu]')[1];
    const labels = [...sub.querySelectorAll('[role^=menuitem] .lbl')].map((e) => e.textContent);
    expect(labels).toEqual(['Default', ...paletteEntries.map((c) => c.name), 'Custom hex…']);
    click(byText('[role=menuitemradio]', 'Blue'));
    await vi.waitFor(() => expect(t.lastArgs('set_pad_color')).toEqual({ i: 3, color: paletteEntries[1].argb }));
  });

  it('dragging_a_tile_onto_another_moves_swaps_or_copies', async () => {
    const t = mockTauri({ get_waveform: [] });
    state.set(snap([pad(), pad({ name: 'B' }), emptyPad()]));
    mountIt(PadTile, { pad: pad(), index: 0 });
    mountIt(PadTile, { pad: pad({ name: 'B' }), index: 1 });
    mountIt(PadTile, { pad: emptyPad(), index: 2 });
    const tiles = qa('[data-pad]');
    let over = tiles[2];
    document.elementFromPoint = () => over;
    const drag = (to: Element, init: PointerEventInit = {}) => {
      over = to;
      const hit = tiles[0].querySelector('.hit')!;
      ptr(hit, 'pointerdown', { clientX: 0, clientY: 0 });
      ptr(hit, 'pointermove', { clientX: 40, clientY: 0 });
      expect(to.classList.contains('drop')).toBe(true);
      ptr(hit, 'pointerup', { clientX: 40, clientY: 0, ...init });
      click(hit); // the click that ends the drag must not play the pad
    };
    drag(tiles[2]);
    await vi.waitFor(() => expect(t.lastArgs('move_pad')).toEqual({ from: 0, to: 2, mode: 'move' }));
    drag(tiles[1]);
    await vi.waitFor(() => expect(t.lastArgs('move_pad')).toEqual({ from: 0, to: 1, mode: 'swap' }));
    drag(tiles[1], { altKey: true });
    await vi.waitFor(() => expect(t.lastArgs('move_pad')).toEqual({ from: 0, to: 1, mode: 'copy' }));
    expect(t.calls.some((c) => c.cmd === 'play_pad')).toBe(false);
  });
});

describe('App pad-feature keys and the native menu', () => {
  function app(pads: PadView[]) {
    const t = mockTauri({ get_waveform: [] });
    state.set(snap(pads));
    mountIt(App);
    return t;
  }

  it('escape_panics_shift_key_restarts_hold_key_up_releases', async () => {
    const t = app([pad({ keyboardShortcut: 'Q' }), pad({ keyboardShortcut: 'W', playMode: 'hold' })]);
    key('keydown', { key: 'Escape' });
    await vi.waitFor(() => expect(t.calls.some((c) => c.cmd === 'panic_stop')).toBe(true));
    key('keydown', { key: 'Q', code: 'KeyQ', shiftKey: true });
    await vi.waitFor(() => expect(t.lastArgs('trigger_pad_restart')).toEqual({ i: 0 }));
    key('keyup', { key: 'q' });
    key('keydown', { key: 'w' });
    key('keyup', { key: 'w' });
    await vi.waitFor(() => expect(t.lastArgs('trigger_release')).toEqual({ i: 1 }));
    expect(t.calls.filter((c) => c.cmd === 'trigger_release')).toHaveLength(1);
  });

  it('menu_event_ids_add_pads_and_toggle_the_mixer', async () => {
    const t = app([pad()]);
    await t.emit('menu', 'add_background_pad');
    await vi.waitFor(() => expect(t.lastArgs('add_pad')).toEqual({ background: true }));
    await t.emit('menu', 'add_pad');
    await vi.waitFor(() => expect(t.lastArgs('add_pad')).toEqual({ background: false }));
    const before = q('aside')!.classList.contains('open');
    await t.emit('menu', 'toggle_mixer');
    flushSync();
    expect(q('aside')!.classList.contains('open')).toBe(!before);
  });
});

describe('BottomBar bank buttons', () => {
  it('show_the_neighbours_and_call_next_and_prev_bank', async () => {
    const t = mockTauri({ next_bank: true, prev_bank: false });
    state.set(snap([pad()]));
    mountIt(BottomBar);
    const prev = q<HTMLButtonElement>('[aria-label^="Previous bank"]')!;
    const next = q<HTMLButtonElement>('[aria-label^="Next bank"]')!;
    expect(prev.disabled).toBe(true);
    expect(next.textContent).toContain('Podcast');
    click(next);
    await vi.waitFor(() => expect(t.calls.some((c) => c.cmd === 'next_bank')).toBe(true));
  });
});

describe('Settings rows', () => {
  it('pad_remaining_and_global_hotkeys_toggle', async () => {
    const t = mockTauri();
    state.set(snap([pad()]));
    mountIt(General);
    click(q('[role=switch][aria-label="Remaining time on pads"]')!);
    await vi.waitFor(() => expect(t.lastArgs('set_setting')).toEqual({ key: 'padRemaining', value: 'false' }));
    click(q('[role=switch][aria-label="Global hotkeys"]')!);
    await vi.waitFor(() => expect(t.lastArgs('set_setting')).toEqual({ key: 'globalHotkeys', value: 'true' }));
  });
});

describe('PadSettings Cue tab', () => {
  function open(p: PadView, handlers = {}) {
    const t = mockTauri({ get_waveform: [], ...handlers });
    state.set(snap([p]));
    mountIt(DialogHost);
    openPadSettings(0);
    flushSync();
    click(byText('[role=tab]', 'Cue'));
    return t;
  }

  it('sets_play_mode_fades_choke_follow_kind_and_colour', async () => {
    const t = open(pad({ fadeInMs: 100, fadeOutMs: 200 }));
    click(byText('[aria-label="Play mode"] button', 'Hold'));
    await vi.waitFor(() => expect(t.lastArgs('set_pad_play_mode')).toEqual({ i: 0, mode: 'hold' }));
    const fadeOut = q<HTMLInputElement>('[aria-label="Fade out (ms)"]')!;
    fadeOut.value = '99999';
    fadeOut.dispatchEvent(new Event('change', { bubbles: true }));
    await vi.waitFor(() => expect(t.lastArgs('set_pad_fades')).toEqual({ i: 0, fadeInMs: 100, fadeOutMs: 10000 }));
    click(byText('[aria-label="Choke group"] button', '3'));
    await vi.waitFor(() => expect(t.lastArgs('set_pad_choke')).toEqual({ i: 0, group: 3 }));
    click(q('[role=switch][aria-label="Follow next"]')!);
    await vi.waitFor(() => expect(t.lastArgs('set_pad_follow')).toEqual({ i: 0, on: true }));
    click(q('[aria-label="Pad colour"] [aria-label="Teal"]')!);
    await vi.waitFor(() => expect(t.lastArgs('set_pad_color')).toEqual({ i: 0, color: paletteEntries[6].argb }));
    click(byText('[aria-label="Pad type"] button', 'Stop all'));
    await vi.waitFor(() => expect(t.lastArgs('set_pad_kind')).toEqual({ i: 0, kind: 'stopAll' }));
  });

  it('trim_fields_and_detect_start_keep_the_other_end', async () => {
    const t = open(pad({ trimStart: 0, trimEnd: 80, durationSeconds: 80 }), {
      detect_pad_trim: { start: 0.2, end: 79.5 },
    });
    const start = q<HTMLInputElement>('[aria-label="Trim start (seconds)"]')!;
    start.value = '1.5';
    start.dispatchEvent(new Event('change', { bubbles: true }));
    await vi.waitFor(() => expect(t.lastArgs('set_pad_trim')).toEqual({ i: 0, start: 1.5, end: 80 }));
    click(byText('button', 'Detect start'));
    await vi.waitFor(() => expect(t.lastArgs('set_pad_trim')).toEqual({ i: 0, start: 0.2, end: 80 }));
    expect(t.lastArgs('detect_pad_trim')).toEqual({ i: 0 });
    const end = q<HTMLInputElement>('[aria-label="Trim end (seconds)"]')!;
    end.value = '';
    end.dispatchEvent(new Event('change', { bubbles: true }));
    await vi.waitFor(() => expect(t.lastArgs('set_pad_trim')).toEqual({ i: 0, start: 0, end: null }));
  });
});
