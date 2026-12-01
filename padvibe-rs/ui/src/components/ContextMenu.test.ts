import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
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
