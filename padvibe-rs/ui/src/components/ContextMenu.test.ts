import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { box, key as sliderKey, manualFrames, ptr } from '../test/faderEvents';
import ContextMenu from './ContextMenu.svelte';

let comp: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
});

function setup() {
  const under = document.createElement('button');
  const underClicks = vi.fn();
  under.addEventListener('click', underClicks);
  document.body.append(under);
  const onclose = vi.fn();
  comp = mount(ContextMenu, { target: document.body, props: { x: 5, y: 5, items: [{ label: 'One', onselect() {} }], onclose } });
  flushSync();
  return { under, underClicks, onclose };
}
const pointerdown = (el: Element, init: MouseEventInit = {}) =>
  el.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true, button: 0, ...init }));

describe('ContextMenu', () => {
  it('a_left_click_outside_closes_and_does_not_reach_what_is_underneath', () => {
    const { under, underClicks, onclose } = setup();
    pointerdown(under);
    under.click();
    expect(onclose).toHaveBeenCalledOnce();
    expect(underClicks).not.toHaveBeenCalled();
    under.click(); // only that one click is swallowed
    expect(underClicks).toHaveBeenCalledOnce();
  });

  it.each([
    ['right_click', { button: 2 }],
    ['ctrl_click_on_macos', { button: 0, ctrlKey: true }],
  ])('%s_outside_closes_but_the_next_click_is_not_eaten', (_n, init) => {
    const { under, underClicks, onclose } = setup();
    pointerdown(under, init); // these produce a contextmenu, never a click
    expect(onclose).toHaveBeenCalledOnce();
    under.click();
    expect(underClicks).toHaveBeenCalledOnce();
  });

  it('a_touch_that_becomes_a_scroll_does_not_eat_the_next_click', () => {
    const { under, underClicks } = setup();
    pointerdown(under);
    under.dispatchEvent(new Event('pointercancel', { bubbles: true }));
    under.click();
    expect(underClicks).toHaveBeenCalledOnce();
  });
});

// ---- rich items, keyboard and submenu ----------------------------------------------------------

const key = (el: Element, k: string, init: KeyboardEventInit = {}) => {
  el.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...init }));
  flushSync();
};
const focusedLabel = () => document.activeElement?.textContent?.trim();
const menus = () => [...document.body.querySelectorAll<HTMLElement>('[role=menu]')];
const labels = (root: ParentNode = document.body) =>
  [...root.querySelectorAll('[role=menuitem],[role=menuitemcheckbox],[role=menuitemradio]')].map((e) => e.textContent?.trim());

function rich(extra: Partial<Parameters<typeof mount>[1]['props'] & object> = {}) {
  const calls: string[] = [];
  const onclose = vi.fn();
  const sub = [
    { label: 'None', onselect: () => calls.push('none'), checked: false, radio: true },
    { label: 'Music', onselect: () => calls.push('music'), checked: true, radio: true },
  ];
  const items = [
    { label: 'Play', hint: 'W', onselect: () => calls.push('play') },
    { label: 'Stop', onselect: () => calls.push('stop'), disabled: true },
    { kind: 'separator' as const },
    { label: 'Loop', checked: true, onselect: () => calls.push('loop') },
    { label: 'Volume', kind: 'slider' as const, ariaLabel: 'Applause volume', value: 0.5, onchange: (v: number) => calls.push(`vol ${v}`) },
    { label: 'Mixer fader', kind: 'submenu' as const, items: sub },
    { kind: 'separator' as const },
    { label: 'Remove pad', danger: true, onselect: () => calls.push('remove') },
  ];
  const opener = document.createElement('button');
  document.body.append(opener);
  opener.focus();
  comp = mount(ContextMenu, { target: document.body, props: { x: 5, y: 5, items, onclose, ...extra } });
  flushSync();
  return { calls, onclose, opener, root: menus()[0] };
}

describe('ContextMenu rich items', () => {
  it('renders_roles_check_marks_separators_hints_and_disabled_state', () => {
    const { root } = rich();
    expect(root.querySelectorAll('[role=separator]')).toHaveLength(2);
    const loop = root.querySelector('[role=menuitemcheckbox]')!;
    expect(loop.getAttribute('aria-checked')).toBe('true');
    const stop = [...root.querySelectorAll('[role=menuitem]')].find((e) => e.textContent?.trim() === 'Stop') as HTMLButtonElement;
    expect(stop.disabled).toBe(true);
    expect(stop.getAttribute('aria-disabled')).toBe('true');
    expect(root.querySelector('.hint')!.textContent).toBe('W');
    expect(root.querySelector('.danger')!.textContent?.trim()).toBe('Remove pad');
    const slider = root.querySelector<HTMLElement>('.vol [role=slider]')!;
    expect(slider.getAttribute('aria-label')).toBe('Applause volume');
    expect(slider.getAttribute('aria-valuenow')).toBe('50');
    expect(slider.getAttribute('aria-valuetext')).toBe('-18.1 dB');
    expect(root.querySelector('.vol .val')!.textContent).toBe('50%');
    const trigger = root.querySelector('[aria-haspopup=menu]')!;
    expect(trigger.getAttribute('aria-expanded')).toBe('false');
    expect(menus()).toHaveLength(1);
  });

  it('selecting_an_item_runs_it_and_closes_the_menu', () => {
    const { calls, onclose, root } = rich();
    (root.querySelector('[role=menuitem]') as HTMLElement).click();
    expect(calls).toEqual(['play']);
    expect(onclose).toHaveBeenCalledOnce();
  });

  it('arrow_keys_home_end_move_focus_and_skip_disabled_rows_and_wrap', () => {
    const { root } = rich();
    expect(focusedLabel()).toContain('Play');
    key(root, 'ArrowDown');
    expect(document.activeElement?.getAttribute('aria-checked')).toBe('true'); // Stop is disabled: on to Loop
    key(root, 'ArrowDown');
    expect(document.activeElement?.getAttribute('aria-label')).toBe('Applause volume');
    key(root, 'ArrowDown');
    expect(focusedLabel()).toContain('Mixer fader');
    key(root, 'End');
    expect(focusedLabel()).toBe('Remove pad');
    key(root, 'ArrowDown');
    expect(focusedLabel()).toContain('Play');
    key(root, 'ArrowUp');
    expect(focusedLabel()).toBe('Remove pad');
    key(root, 'Home');
    expect(focusedLabel()).toContain('Play');
  });

  it('escape_closes_and_returns_focus_to_the_opener', () => {
    const { onclose, opener, root } = rich();
    expect(document.activeElement).not.toBe(opener);
    key(root, 'Escape');
    expect(onclose).toHaveBeenCalledOnce();
    expect(document.activeElement).toBe(opener);
  });

  it('focus_returns_to_a_given_element_instead_of_the_one_focused_at_open', () => {
    const target = document.createElement('button');
    document.body.append(target);
    const { root } = rich({ returnTo: () => target });
    key(root, 'Escape');
    expect(document.activeElement).toBe(target);
  });

  it('the_volume_slider_is_the_shared_slider_that_applies_live_per_frame_and_keeps_the_menu_open', () => {
    const frames = manualFrames();
    frames.install(vi);
    const { calls, onclose, root } = rich();
    const slider = root.querySelector<HTMLElement>('.vol [role=slider]')!;
    expect(slider.closest('.vs')).toBe(slider); // VolumeSlider, not a native range input
    expect(root.querySelector('input[type=range]')).toBeNull();
    box(slider, 112, 16); // 12 px thumb: the centre travels 6..106
    ptr(slider, 'pointerdown', 6, 8);
    ptr(slider, 'pointermove', 56, 8);
    ptr(slider, 'pointermove', 76, 8);
    expect(calls).toEqual([]);
    expect(root.querySelector('.vol .val')!.textContent).toBe('70%'); // follows at once
    frames.run();
    expect(calls).toEqual(['vol 0.7']);
    ptr(slider, 'pointermove', 66, 8);
    ptr(slider, 'pointerup', 66, 8);
    expect(calls).toEqual(['vol 0.7', 'vol 0.6']); // the final call needs no frame
    expect(onclose).not.toHaveBeenCalled();
    vi.restoreAllMocks();
  });

  it('left_right_adjust_the_slider_by_one_percent', () => {
    const { calls, root } = rich();
    const slider = root.querySelector<HTMLElement>('.vol [role=slider]')!;
    slider.focus();
    sliderKey(slider, 'ArrowRight');
    sliderKey(slider, 'ArrowLeft', { shiftKey: true });
    expect(calls).toEqual(['vol 0.51', 'vol 0.46']);
  });

  it('up_and_down_leave_the_slider_for_the_neighbouring_rows', () => {
    const { calls, root } = rich();
    const slider = root.querySelector<HTMLElement>('.vol [role=slider]')!;
    slider.focus();
    key(slider, 'ArrowUp');
    expect(focusedLabel()).toBe('Loop');
    expect(calls).toEqual([]);
  });

  it('right_arrow_opens_the_submenu_left_and_escape_close_only_it', () => {
    const { onclose, root } = rich();
    const trigger = root.querySelector<HTMLElement>('[aria-haspopup=menu]')!;
    trigger.focus();
    key(trigger, 'ArrowRight');
    expect(menus()).toHaveLength(2);
    expect(trigger.getAttribute('aria-expanded')).toBe('true');
    expect(focusedLabel()).toBe('None');
    key(document.activeElement!, 'ArrowDown');
    expect(focusedLabel()).toContain('Music');
    expect(document.activeElement?.getAttribute('role')).toBe('menuitemradio');
    expect(document.activeElement?.getAttribute('aria-checked')).toBe('true');
    key(document.activeElement!, 'ArrowLeft');
    expect(menus()).toHaveLength(1);
    expect(document.activeElement).toBe(trigger);
    expect(onclose).not.toHaveBeenCalled();

    key(trigger, 'ArrowRight');
    key(document.activeElement!, 'Escape');
    expect(menus()).toHaveLength(1);
    expect(document.activeElement).toBe(trigger);
    expect(onclose).not.toHaveBeenCalled();
  });

  it('submenu_opens_on_hover_and_click_and_picking_an_entry_closes_everything', () => {
    const { calls, onclose, root } = rich();
    const trigger = root.querySelector<HTMLElement>('[aria-haspopup=menu]')!;
    trigger.dispatchEvent(new MouseEvent('mouseenter'));
    flushSync();
    expect(menus()).toHaveLength(2);
    // hovering a plain row closes it again
    root.querySelector('[role=menuitem]')!.dispatchEvent(new MouseEvent('mouseenter'));
    flushSync();
    expect(menus()).toHaveLength(1);
    trigger.click();
    flushSync();
    expect(menus()).toHaveLength(2);
    expect(labels(menus()[1])).toEqual(['None', 'Music']);
    (menus()[1].querySelector('[role=menuitemradio]') as HTMLElement).click();
    expect(calls).toEqual(['none']);
    expect(onclose).toHaveBeenCalledOnce();
  });

  it('a_pointer_press_inside_the_submenu_is_not_an_outside_click', () => {
    const { onclose, root } = rich();
    root.querySelector<HTMLElement>('[aria-haspopup=menu]')!.click();
    flushSync();
    pointerdown(menus()[1].querySelector('button')!);
    expect(onclose).not.toHaveBeenCalled();
  });
});
