import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { initialDecks } from '../dev/demoBroadcast';
import { dialogStack } from '../lib/dialogs';
import { decks } from '../lib/stores';
import type { DecksView } from '../lib/types';
import { mockTauri, type Handler } from '../test/mockTauri';
import DeckWindow from './DeckWindow.svelte';

let comp: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
  decks.set(null);
  dialogStack.set([]);
  vi.restoreAllMocks();
  delete (document as { elementFromPoint?: unknown }).elementFromPoint;
});
/** jsdom has no layout: say which element is under every point. */
const at = (hit: () => Element | null) => (document.elementFromPoint = hit);

function show(over: (k: DecksView) => void = () => {}, handlers: Record<string, Handler> = {}) {
  const t = mockTauri(handlers);
  const k = initialDecks();
  over(k);
  decks.set(k);
  comp = mount(DeckWindow, { target: document.body });
  flushSync();
  return t;
}
const deck = (i: number) => document.querySelector<HTMLElement>(`[data-deck="${i}"]`)!;
const button = (text: string, root: ParentNode = document) =>
  [...root.querySelectorAll<HTMLButtonElement>('button')].find(
    (b) => b.textContent?.trim() === text || b.getAttribute('aria-label') === text,
  )!;
const click = (el: HTMLElement) => {
  el.click();
  flushSync();
};
const change = (el: HTMLInputElement | HTMLSelectElement, value: string, ev = 'change') => {
  el.value = value;
  el.dispatchEvent(new Event(ev, { bubbles: true }));
  flushSync();
};
const rows = (i: number) => [...deck(i).querySelectorAll<HTMLElement>('li.item')];

describe('deck window', () => {
  it('shows_two_decks_side_by_side_with_title_time_and_their_playlists', () => {
    show((k) => Object.assign(k.decks[0], { positionS: 65, durationS: 200 }));
    expect(document.querySelectorAll('[data-deck]')).toHaveLength(2);
    expect(deck(0).querySelector('[data-testid=deck-title]')!.textContent).toBe('Sunrise Theme');
    expect(deck(0).querySelector('[aria-label="Deck 1 position"]')!.textContent).toBe('1:05');
    expect(deck(0).textContent).toContain('−2:15');
    expect(rows(0).map((r) => r.querySelector('.t')!.textContent)).toEqual(['Sunrise Theme', 'Coffee Run', 'Traffic Update Bed', 'ഉദയം']);
    expect(rows(0)[0].classList.contains('current')).toBe(true);
    expect(deck(1).querySelector('[role=slider][aria-label="Deck 2 volume"]')).not.toBeNull();
  });

  it('play_pause_and_cue_call_the_deck_commands', async () => {
    const t = show();
    click(button('Play deck 1'));
    await vi.waitFor(() => expect(t.lastArgs('deck_play')).toEqual({ deck: 0 }));
    decks.update((k) => {
      const n = structuredClone(k!);
      n.decks[0].playing = true;
      return n;
    });
    flushSync();
    click(button('Pause deck 1'));
    await vi.waitFor(() => expect(t.lastArgs('deck_pause')).toEqual({ deck: 0 }));
    click(button('Cue', deck(1).querySelector('.transport')!));
    await vi.waitFor(() => expect(t.lastArgs('deck_cue')).toEqual({ deck: 1 }));
  });

  it('an_empty_deck_cannot_play_or_seek', () => {
    show((k) => Object.assign(k.decks[1], { path: null, title: '', durationS: 0 }));
    expect(button('Play deck 2').disabled).toBe(true);
    expect(deck(1).querySelector<HTMLInputElement>('input[aria-label="Deck 2 seek"]')!.disabled).toBe(true);
    expect(deck(1).querySelector('[data-testid=deck-title]')!.textContent).toBe('No track');
  });

  it('seek_sends_seconds_and_routing_toggles_send_both_flags', async () => {
    const t = show((k) => Object.assign(k.decks[0], { durationS: 200 }));
    change(deck(0).querySelector<HTMLInputElement>('input[aria-label="Deck 1 seek"]')!, '250');
    await vi.waitFor(() => expect(t.lastArgs('deck_seek')).toEqual({ deck: 0, seconds: 50 }));
    click(button('To air', deck(0)));
    await vi.waitFor(() => expect(t.lastArgs('deck_routing')).toEqual({ deck: 0, toProgram: false, toCue: false }));
    click(button('Cue', deck(0).querySelector('.routing')!));
    await vi.waitFor(() => expect(t.lastArgs('deck_routing')).toEqual({ deck: 0, toProgram: true, toCue: true }));
  });

  it('load_file_opens_the_picker_and_loads_the_deck', async () => {
    const t = show(() => {}, { 'plugin:dialog|open': '/music/New.mp3' });
    click(button('Load file…', deck(1)));
    await vi.waitFor(() => expect(t.lastArgs('deck_load')).toEqual({ deck: 1, path: '/music/New.mp3' }));
  });

  it('playlist_rows_load_on_double_click_or_load_and_remove_with_x', async () => {
    const t = show();
    rows(0)[2].dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    await vi.waitFor(() => expect(t.lastArgs('deck_load')).toEqual({ deck: 0, path: '/music/Traffic Update Bed.mp3' }));
    click(button('Load Coffee Run'));
    await vi.waitFor(() => expect(t.lastArgs('deck_load')).toEqual({ deck: 0, path: '/music/Coffee Run.mp3' }));
    click(button('Remove Coffee Run'));
    await vi.waitFor(() => expect(t.lastArgs('playlist_remove')).toEqual({ id: 1, itemId: 2 }));
  });

  it('dragging_a_row_onto_another_reorders_the_playlist', async () => {
    const t = show();
    const [first, , third] = rows(0);
    const ev = (type: string) => {
      const e = new Event(type, { bubbles: true, cancelable: true });
      Object.defineProperty(e, 'dataTransfer', { value: { setData() {} } });
      return e;
    };
    first.dispatchEvent(ev('dragstart'));
    third.dispatchEvent(ev('dragover'));
    flushSync();
    expect(third.classList.contains('over')).toBe(true);
    third.dispatchEvent(ev('drop'));
    await vi.waitFor(() => expect(t.lastArgs('playlist_move')).toEqual({ id: 1, from: 0, to: 2 }));
  });

  it('files_dropped_on_a_playlist_are_appended_and_unsupported_ones_skipped', async () => {
    const t = show();
    at(() => rows(1)[0]);
    await t.emit('file_drop', { paths: ['/m/a.mp3', '/m/notes.txt', '/m/b.flac'], x: 10, y: 10 });
    await vi.waitFor(() => expect(t.lastArgs('playlist_add')).toEqual({ id: 2, paths: ['/m/a.mp3', '/m/b.flac'] }));
  });

  it('a_drop_outside_any_playlist_does_nothing', async () => {
    const t = show();
    at(() => document.querySelector('header'));
    await t.emit('file_drop', { paths: ['/m/a.mp3'], x: 10, y: 10 });
    await new Promise((r) => setTimeout(r, 10));
    expect(t.lastArgs('playlist_add')).toBeUndefined();
  });

  it('the_playlist_picker_switches_or_creates_a_playlist', async () => {
    const t = show(() => {}, { playlist_create: 7 });
    const sel = deck(1).querySelector<HTMLSelectElement>('select[aria-label="Deck 2 playlist"]')!;
    expect(sel.value).toBe('2');
    change(sel, '1');
    await vi.waitFor(() => expect(t.lastArgs('deck_set_playlist')).toEqual({ deck: 1, playlistId: 1 }));
    change(sel, '');
    await vi.waitFor(() => expect(t.lastArgs('deck_set_playlist')).toEqual({ deck: 1, playlistId: null }));
    change(sel, 'new');
    await vi.waitFor(() => expect(document.querySelector('[role=dialog] input')).not.toBeNull());
    const input = document.querySelector<HTMLInputElement>('[role=dialog] input')!;
    change(input, 'Drive time', 'input');
    input.closest('form')?.requestSubmit() ?? click(button('Create'));
    await vi.waitFor(() => expect(t.lastArgs('playlist_create')).toEqual({ name: 'Drive time' }));
    await vi.waitFor(() => expect(t.lastArgs('deck_set_playlist')).toEqual({ deck: 1, playlistId: 7 }));
  });

  it('crossfader_auto_next_and_fade_length', async () => {
    const t = show();
    const xf = document.querySelector<HTMLInputElement>('input[aria-label=Crossfader]')!;
    expect(xf.value).toBe('50');
    change(xf, '80', 'input');
    change(xf, '80');
    await vi.waitFor(() => expect(t.lastArgs('deck_crossfader')).toEqual({ v: 0.8 }));
    xf.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    await vi.waitFor(() => expect(t.lastArgs('deck_crossfader')).toEqual({ v: 0.5 }));
    click(button('Auto-next'));
    await vi.waitFor(() => expect(t.lastArgs('set_setting')).toEqual({ key: 'deckAutoNext', value: 'false' }));
    change(document.querySelector<HTMLInputElement>('input[aria-label="Crossfade length (ms)"]')!, '4500');
    await vi.waitFor(() => expect(t.lastArgs('set_setting')).toEqual({ key: 'deckFadeMs', value: '4500' }));
  });
});
