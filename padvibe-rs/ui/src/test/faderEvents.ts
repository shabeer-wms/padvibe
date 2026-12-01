import { flushSync } from 'svelte';

/** jsdom has no layout: give a control a box. */
export function box(el: Element, w: number, h: number) {
  el.getBoundingClientRect = () => ({ x: 0, y: 0, left: 0, top: 0, right: w, bottom: h, width: w, height: h, toJSON() {} }) as DOMRect;
}
/** jsdom may lack PointerEvent; a MouseEvent with the pointer type carries what the controls read. */
export function ptr(
  el: Element,
  type: 'pointerdown' | 'pointermove' | 'pointerup' | 'pointercancel' | 'lostpointercapture',
  x: number,
  y: number,
  init: MouseEventInit & { pointerId?: number } = {},
) {
  const { pointerId = 1, ...mouse } = init;
  const e = new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, clientX: x, clientY: y, ...mouse });
  Object.defineProperty(e, 'pointerId', { value: pointerId });
  el.dispatchEvent(e);
  flushSync();
}
/** A real double-click on a point: the events a browser fires, in order. */
export function doubleClick(el: Element, x: number, y: number) {
  for (let n = 0; n < 2; n++) {
    ptr(el, 'pointerdown', x, y);
    ptr(el, 'pointerup', x, y);
    el.dispatchEvent(new MouseEvent('click', { bubbles: true, clientX: x, clientY: y, detail: n + 1 }));
  }
  el.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, clientX: x, clientY: y, detail: 2 }));
  flushSync();
}
export function key(el: Element, k: string, init: KeyboardEventInit = {}) {
  const e = new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...init });
  el.dispatchEvent(e);
  flushSync();
  return e;
}
export function wheel(el: Element, deltaY: number, init: WheelEventInit = {}) {
  const e = new WheelEvent('wheel', { deltaY, bubbles: true, cancelable: true, ...init });
  el.dispatchEvent(e);
  flushSync();
  return e;
}
/** Collects animation-frame callbacks so a test decides when a frame happens. */
export function manualFrames() {
  const cbs: FrameRequestCallback[] = [];
  return {
    install: (vi: typeof import('vitest').vi) => {
      vi.spyOn(globalThis, 'requestAnimationFrame').mockImplementation((cb) => cbs.push(cb));
      vi.spyOn(globalThis, 'cancelAnimationFrame').mockImplementation(() => {});
    },
    run: () => cbs.splice(0).forEach((cb) => cb(0)),
  };
}
