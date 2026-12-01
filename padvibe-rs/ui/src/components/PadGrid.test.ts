import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { mockTauri } from '../test/mockTauri';
import { emptyPad, pad } from '../test/fixtures';
import { get } from 'svelte/store';
import { dialogStack } from '../lib/dialogs';
import { notices, state, transport } from '../lib/stores';
import type { StateSnapshot } from '../lib/types';
import PadGrid from './PadGrid.svelte';

let comp: ReturnType<typeof mount> | undefined;
const scrollIntoView = Element.prototype.scrollIntoView;
afterEach(() => {
  Element.prototype.scrollIntoView = scrollIntoView;
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
  state.set(null);
  transport.set(null);
});

const snapshot = (pads = [pad(), pad({ name: 'B' }), emptyPad(), pad({ name: 'Rain', isBackground: true }), pad({ name: 'Fire', isBackground: true })]) =>
  ({ banks: [{ id: 'b', name: 'Main', pads }], activeBank: 0, settings: { gridColumns: 5 } }) as unknown as StateSnapshot;

describe('PadGrid', () => {
  it('grid_splits_foreground_and_background_sections', () => {
    mockTauri({ get_waveform: [] });
    state.set(snapshot());
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    const idx = (s: string) => [...document.querySelectorAll(`[data-section=${s}] [data-pad]`)].map((e) => e.getAttribute('data-pad'));
    expect(idx('foreground')).toEqual(['0', '1', '2']);
    expect(idx('background')).toEqual(['3', '4']);
    expect(document.querySelector('[data-section=foreground] .count')!.textContent).toBe('2 / 3');
    expect(document.querySelector('[data-section=background] .count')!.textContent).toBe('2 / 2');
    expect(document.body.textContent).toContain('excluded from the API and the master timer');
  });

  it('live_transport_state_overrides_the_snapshot', () => {
    mockTauri({ get_waveform: [] });
    state.set(snapshot());
    const t = (st: string) => ({ state: st, positionSeconds: 5, durationSeconds: 90 });
    transport.set({ pads: [t('playing'), t('stopped'), t('empty'), t('stopped'), t('stopped')], remainingSeconds: 0, formattedRemaining: '00:00', urgency: 'normal', activeVoices: 1 } as never);
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    expect(document.querySelector('[data-pad="0"]')!.classList.contains('playing')).toBe(true);
    expect(document.querySelector('[data-pad="2"]')!.classList.contains('empty')).toBe(true);
    transport.update((x) => ({ ...x!, pads: x!.pads.slice(0, 2) })); // stale snapshot from another bank
    flushSync();
    expect(document.querySelector('[data-pad="0"]')!.classList.contains('playing')).toBe(false);
  });

  it('drop_maps_pointer_to_tile_and_rejects_bad_extension_with_toast', async () => {
    const tauri = mockTauri({ get_waveform: [] });
    state.set(snapshot());
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    // jsdom has no layout: give the tiles 100x100 boxes side by side, so (150, 50) is tile 1.
    document.querySelectorAll<HTMLElement>('[data-pad]').forEach((t, n) => {
      t.getBoundingClientRect = () => ({ left: n * 100, right: n * 100 + 100, top: 0, bottom: 100 }) as DOMRect;
    });
    await tauri.emit('file_drop', { paths: ['/x/clip.WAV'], x: 150, y: 50 });
    await vi.waitFor(() => expect(tauri.lastArgs('assign_file')).toEqual({ i: 1, path: '/x/clip.WAV' }));
    await tauri.emit('file_drop', { paths: ['/x/notes.txt'], x: 150, y: 50 });
    await vi.waitFor(() => expect(tauri.calls.filter((c) => c.cmd === 'assign_file')).toHaveLength(1));
    expect(get(notices).map((n) => n.text)).toContain('Unsupported file type: notes.txt');
  });

  it('drops_are_ignored_while_a_dialog_is_open', async () => {
    notices.set([]);
    const tauri = mockTauri({ get_waveform: [] });
    state.set(snapshot());
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    document.querySelectorAll<HTMLElement>('[data-pad]').forEach((t) => {
      t.getBoundingClientRect = () => ({ left: 0, right: 100, top: 0, bottom: 100 }) as DOMRect;
    });
    dialogStack.set([{ kind: 'settings', section: 'general' }]);
    await tauri.emit('file_drop', { paths: ['/x/clip.wav'], x: 5, y: 5 });
    await tauri.emit('file_drop', { paths: ['/x/notes.txt'], x: 5, y: 5 });
    expect(tauri.calls.some((c) => c.cmd === 'assign_file')).toBe(false);
    expect(get(notices)).toEqual([]);
    dialogStack.set([]);
  });

  it('each_section_ends_with_its_own_add_tile', () => {
    mockTauri({ get_waveform: [] });
    state.set(snapshot());
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    for (const [section, label] of [['foreground', 'Add pad'], ['background', 'Add background pad']]) {
      const add = document.querySelectorAll(`[data-section=${section}] [aria-label="${label}"]`);
      expect(add).toHaveLength(1);
      expect(document.querySelector(`[data-section=${section}] .grid`)!.lastElementChild).toBe(add[0]);
      expect(add[0].tagName).toBe('BUTTON');
      expect(add[0].textContent).toContain('Add pad');
      expect(add[0].classList.contains('tile')).toBe(false); // layout code counts .tile as pads
    }
    expect(document.querySelector('[data-section=foreground] .count')!.textContent).toBe('2 / 3'); // not a pad
    expect(document.querySelector('[data-section=background] .count')!.textContent).toBe('2 / 2');
  });

  it('the_background_section_is_shown_with_only_its_add_tile_when_it_has_no_pads', () => {
    mockTauri({ get_waveform: [] });
    state.set(snapshot([pad(), emptyPad()]));
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    const bg = document.querySelector('[data-section=background]')!;
    expect(bg.querySelector('.count')!.textContent).toBe('0 / 0');
    expect(bg.querySelectorAll('[data-pad]')).toHaveLength(0);
    expect([...bg.querySelector('.grid')!.children].map((e) => e.getAttribute('aria-label'))).toEqual(['Add background pad']);
  });

  it('the_background_add_tile_follows_the_last_background_pad_in_tab_order', () => {
    mockTauri({ get_waveform: [] });
    state.set(snapshot());
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    const tabbable = [...document.querySelectorAll<HTMLElement>('[data-section=background] button')].filter((e) => e.tabIndex >= 0);
    expect(tabbable.at(-1)!.getAttribute('aria-label')).toBe('Add background pad');
  });

  it('add_tile_click_calls_add_pad_with_its_section_and_does_not_append_locally', async () => {
    const tauri = mockTauri({ get_waveform: [] });
    state.set(snapshot());
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    document.querySelector<HTMLElement>('[aria-label="Add pad"]')!.click();
    await vi.waitFor(() => expect(tauri.calls.filter((c) => c.cmd === 'add_pad')).toHaveLength(1));
    expect(tauri.lastArgs('add_pad')).toEqual({ background: false });
    document.querySelector<HTMLElement>('[aria-label="Add background pad"]')!.click();
    await vi.waitFor(() => expect(tauri.calls.filter((c) => c.cmd === 'add_pad')).toHaveLength(2));
    expect(tauri.lastArgs('add_pad')).toEqual({ background: true });
    flushSync();
    expect(document.querySelectorAll('[data-pad]')).toHaveLength(5);
  });

  it('the_new_pad_is_focused_and_scrolled_into_view_when_the_state_has_one_more', async () => {
    mockTauri({ get_waveform: [] });
    const pads = [pad(), pad({ name: 'B' }), emptyPad()];
    state.set(snapshot(pads));
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    document.querySelector<HTMLElement>('[aria-label="Add pad"]')!.click();
    await Promise.resolve();
    state.set(snapshot([...pads, emptyPad({ name: 'Pad 4' })]));
    flushSync();
    const tile3 = document.querySelector('[data-pad="3"]')!;
    expect(document.activeElement).toBe(tile3.querySelector('.hit'));
    expect(scroll).toHaveBeenCalledOnce();
    // an unrelated later change does not steal focus again
    (document.activeElement as HTMLElement).blur();
    state.set(snapshot([...pads, emptyPad({ name: 'Pad 4' }), emptyPad({ name: 'Pad 5' })]));
    flushSync();
    expect(document.activeElement).toBe(document.body);
  });

  it('the_new_background_pad_lands_in_the_background_section_and_is_focused', async () => {
    mockTauri({ get_waveform: [] });
    const pads = [pad(), pad({ name: 'B' }), pad({ name: 'Rain', isBackground: true })];
    state.set(snapshot(pads));
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    document.querySelector<HTMLElement>('[aria-label="Add background pad"]')!.click();
    await Promise.resolve();
    state.set(snapshot([...pads, emptyPad({ name: 'Pad 4', isBackground: true })]));
    flushSync();
    const inBg = [...document.querySelectorAll('[data-section=background] [data-pad]')].map((e) => e.getAttribute('data-pad'));
    expect(inBg).toEqual(['2', '3']);
    expect(document.activeElement).toBe(document.querySelector('[data-pad="3"] .hit'));
    expect(document.querySelector('[data-section=background] .grid')!.lastElementChild!.getAttribute('aria-label')).toBe('Add background pad');
  });

  it('a_pad_added_in_the_other_section_does_not_take_the_focus', async () => {
    mockTauri({ get_waveform: [] });
    const pads = [pad(), pad({ name: 'Rain', isBackground: true })];
    state.set(snapshot(pads));
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    document.querySelector<HTMLElement>('[aria-label="Add background pad"]')!.click();
    await Promise.resolve();
    state.set(snapshot([...pads, emptyPad({ name: 'Pad 3' })])); // foreground pad arrived instead
    flushSync();
    expect(document.activeElement).toBe(document.body);
  });

  it('a_failed_add_clears_the_pending_focus', async () => {
    mockTauri({ get_waveform: [], add_pad: () => { throw new Error('boom'); } });
    const pads = [pad(), pad({ name: 'B' })];
    state.set(snapshot(pads));
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    document.querySelector<HTMLElement>('[aria-label="Add pad"]')!.click();
    await vi.waitFor(() => expect(get(notices).length).toBeGreaterThan(0));
    state.set(snapshot([...pads, emptyPad({ name: 'Pad 3' })]));
    flushSync();
    expect(document.activeElement).toBe(document.body);
  });

  it('a_pending_add_expires_when_no_pad_arrives', async () => {
    vi.useFakeTimers();
    try {
      mockTauri({ get_waveform: [] });
      const pads = [pad(), pad({ name: 'B' })];
      state.set(snapshot(pads));
      comp = mount(PadGrid, { target: document.body });
      flushSync();
      document.querySelector<HTMLElement>('[aria-label="Add pad"]')!.click();
      await vi.advanceTimersByTimeAsync(10_000);
      state.set(snapshot([...pads, emptyPad({ name: 'Pad 3' })]));
      flushSync();
      expect(document.activeElement).toBe(document.body);
    } finally {
      vi.useRealTimers();
    }
  });

  it('remove_is_disabled_in_the_menu_when_the_bank_has_one_pad', () => {
    mockTauri({ get_waveform: [] });
    state.set(snapshot([pad()]));
    comp = mount(PadGrid, { target: document.body });
    flushSync();
    document.querySelector('[data-pad="0"]')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 5, clientY: 5 }));
    flushSync();
    const remove = [...document.querySelectorAll<HTMLButtonElement>('[role=menuitem]')].find((e) => e.textContent?.trim() === 'Remove pad')!;
    expect(remove.disabled).toBe(true);
  });
});
