import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { reactiveProps } from '../test/props.svelte';
import SeekBar from './SeekBar.svelte';

let comp: ReturnType<typeof mount> | undefined;
afterEach(() => {
  vi.useRealTimers();
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
});

const frame = () => new Promise((r) => requestAnimationFrame(() => r(null)));
const ptr = (el: Element, type: string, init: MouseEventInit = {}) =>
  el.dispatchEvent(new MouseEvent(type, { bubbles: true, button: 0, ...init }));
const q = <T extends Element = HTMLElement>(s: string) => document.body.querySelector<T>(s)!;
const fill = () => q('.fill').style.width;

function bar(over: Record<string, unknown> = {}) {
  const onseek = vi.fn();
  const onskip = vi.fn();
  const props = reactiveProps({ progress: 0, position: 0, duration: 90, live: false, onseek, onskip, ...over });
  comp = mount(SeekBar, { target: document.body, props });
  flushSync();
  // jsdom has no layout: the track spans x 100..300, so clientX 150 is 25 %.
  q('.track').getBoundingClientRect = () => ({ left: 100, right: 300, width: 200, top: 0, bottom: 3, height: 3, x: 100, y: 0 }) as DOMRect;
  return { onseek, onskip, props, el: q('.seek') };
}

describe('SeekBar', () => {
  it('is a slider whose value text carries the position and the total', () => {
    const { el } = bar({ position: 42 });
    expect(el.getAttribute('role')).toBe('slider');
    expect(el.getAttribute('aria-valuetext')).toBe('0:42 of 1:30');
    expect(el.getAttribute('aria-valuemax')).toBe('90');
    expect(el.getAttribute('aria-valuenow')).toBe('42');
  });

  it('drag fractions are clamped to 0 and 1 and the release sends the last one at once', () => {
    const { el, onseek } = bar();
    ptr(el, 'pointerdown', { clientX: 20 });
    ptr(el, 'pointerup', { clientX: 20 });
    expect(onseek).toHaveBeenLastCalledWith(0);
    ptr(el, 'pointerdown', { clientX: 150 });
    ptr(el, 'pointerup', { clientX: 900 });
    expect(onseek).toHaveBeenLastCalledWith(1);
  });

  it('keys skip five seconds and jump to the ends, and other keys pass through', () => {
    const { el, onseek, onskip } = bar();
    const press = (key: string) => {
      const e = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true });
      el.dispatchEvent(e);
      return e;
    };
    press('ArrowRight');
    expect(onskip).toHaveBeenLastCalledWith(5);
    press('ArrowLeft');
    expect(onskip).toHaveBeenLastCalledWith(-5);
    press('Home');
    expect(onseek).toHaveBeenLastCalledWith(0);
    press('End');
    expect(onseek).toHaveBeenLastCalledWith(1);
    expect(press('q').defaultPrevented).toBe(false);
  });

  it('a stopped pad still sends the seek, but the thumb returns to the reported progress on release', () => {
    const { el, onseek } = bar({ live: false, progress: 0 });
    ptr(el, 'pointerdown', { clientX: 150 });
    flushSync();
    expect(fill()).toBe('25%'); // follows the pointer while it is down
    ptr(el, 'pointerup', { clientX: 150 });
    expect(onseek).toHaveBeenLastCalledWith(0.25);
    flushSync();
    expect(fill()).toBe('0%'); // progress is still 0: nothing is pretended
  });

  it('a live pad keeps the pointer position until the next progress arrives', () => {
    const { el, props } = bar({ live: true, progress: 0.1 });
    ptr(el, 'pointerdown', { clientX: 150 });
    ptr(el, 'pointerup', { clientX: 150 });
    flushSync();
    expect(fill()).toBe('25%');
    props.progress = 0.3;
    flushSync();
    expect(fill()).toBe('30%');
  });

  it('a live pad also lets go after 250 ms when no progress arrives', () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const { el } = bar({ live: true, progress: 0.1 });
    ptr(el, 'pointerdown', { clientX: 150 });
    ptr(el, 'pointerup', { clientX: 150 });
    flushSync();
    vi.advanceTimersByTime(249);
    flushSync();
    expect(fill()).toBe('25%');
    vi.advanceTimersByTime(2);
    flushSync();
    expect(fill()).toBe('10%');
  });

  it.each(['pointercancel', 'lostpointercapture'])('%s mid-drag drops the pending seek and the scrub', async (type) => {
    const { el, onseek } = bar({ live: true, progress: 0.1 });
    ptr(el, 'pointerdown', { clientX: 150 }); // schedules a seek for the next frame
    ptr(el, type);
    flushSync();
    await frame();
    await frame();
    expect(onseek).not.toHaveBeenCalled();
    expect(fill()).toBe('10%');
  });

  it('lostpointercapture after a normal release does not undo anything', () => {
    const { el, onseek } = bar({ live: true });
    ptr(el, 'pointerdown', { clientX: 150 });
    ptr(el, 'pointerup', { clientX: 150 });
    ptr(el, 'lostpointercapture'); // fired by the browser right after pointerup
    expect(onseek).toHaveBeenCalledTimes(1);
    expect(onseek).toHaveBeenLastCalledWith(0.25);
  });

  it('unmounting mid-drag sends no stale seek', async () => {
    const { el, onseek } = bar({ live: true });
    ptr(el, 'pointerdown', { clientX: 150 });
    unmount(comp!);
    comp = undefined;
    await frame();
    await frame();
    expect(onseek).not.toHaveBeenCalled();
  });
});
