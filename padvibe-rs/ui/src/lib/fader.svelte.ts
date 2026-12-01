import { onDestroy, untrack } from 'svelte';
import { Drag, clamp01, keyValue, pointerFraction, wheelValue } from './faderInput';
import { throttleFrame } from './throttle';

/** After a release or a key/wheel step the local value is kept until the backend has had time to echo it. */
const HOLD_MS = 300;

export interface FaderOptions {
  /** The value from outside (a state snapshot), as a position 0..1. */
  value: () => number;
  /** Called at most once per animation frame while the value moves, and once more at the end. */
  onvolume: (v: number) => void;
  vertical: boolean;
  /** Thumb length along the travel, px. */
  thumb: number;
  /** In a menu, Up/Down/Home/End belong to the menu. */
  menu?: boolean;
  /** The value changed from outside (MIDI, HTTP, another control) while this control was idle. */
  onexternal?: () => void;
}

/**
 * Behaviour shared by every volume control: the local value that wins while the user is dragging,
 * pointer drag with Shift for fine control, wheel, keyboard and double-click reset, one IPC call
 * per frame, and whether the thumb should animate. Call it while a component initialises and put
 * `use:fader.action` on the slider element.
 */
export function createFader(o: FaderOptions) {
  let draft = $state<number | null>(null);
  let dragging = $state(false);
  let reduced = $state(false);
  const shown = $derived(draft ?? clamp01(o.value()));

  const send = throttleFrame(o.onvolume);
  let holdTimer: ReturnType<typeof setTimeout> | undefined;
  const hold = () => {
    clearTimeout(holdTimer);
    holdTimer = setTimeout(() => {
      if (!dragging) draft = null;
    }, HOLD_MS);
  };
  const step = (v: number, now = false) => {
    draft = v;
    send(v);
    if (now) send.flush();
    hold();
  };
  onDestroy(() => {
    clearTimeout(holdTimer);
    send.flush();
  });

  if (typeof matchMedia === 'function') {
    const mq = matchMedia('(prefers-reduced-motion: reduce)');
    reduced = mq.matches;
    $effect(() => {
      const on = (e: MediaQueryListEvent) => (reduced = e.matches);
      mq.addEventListener?.('change', on);
      return () => mq.removeEventListener?.('change', on);
    });
  }

  let prev: number | undefined;
  $effect(() => {
    const v = o.value();
    untrack(() => {
      if (prev !== undefined && v !== prev && draft === null && !dragging) o.onexternal?.();
      prev = v;
    });
  });

  function action(node: HTMLElement) {
    let drag: Drag | null = null;
    const frac = (e: MouseEvent) => {
      const r = node.getBoundingClientRect();
      return o.vertical
        ? pointerFraction(e.clientY, r.top, r.height, o.thumb, true)
        : pointerFraction(e.clientX, r.left, r.width, o.thumb, false);
    };
    const down = (e: PointerEvent) => {
      if (e.button !== 0) return;
      node.setPointerCapture?.(e.pointerId);
      clearTimeout(holdTimer);
      drag = new Drag(shown, frac(e), e.shiftKey);
      dragging = true;
      draft = drag.value;
      send(draft);
    };
    const move = (e: PointerEvent) => {
      if (!drag) return;
      draft = drag.move(frac(e), e.shiftKey);
      send(draft);
    };
    const up = (e: PointerEvent) => {
      if (!drag) return;
      if (e.type === 'pointerup') draft = drag.move(frac(e), e.shiftKey);
      drag = null;
      dragging = false;
      send(draft!);
      send.flush();
      hold();
    };
    const wheel = (e: WheelEvent) => {
      if (drag || !(node.matches(':hover') || node.contains(document.activeElement))) return;
      const v = wheelValue(shown, e.deltaY || e.deltaX, e.shiftKey);
      if (v === null) return;
      e.preventDefault();
      step(v);
    };
    const keydown = (e: KeyboardEvent) => {
      if (e.altKey || e.ctrlKey || e.metaKey) return;
      const v = keyValue(e.key, e.shiftKey, shown, o.menu);
      if (v === null) return;
      e.preventDefault();
      e.stopPropagation();
      step(v, true);
    };
    const dbl = () => step(1, true);

    node.addEventListener('pointerdown', down);
    node.addEventListener('pointermove', move);
    node.addEventListener('pointerup', up);
    node.addEventListener('pointercancel', up);
    node.addEventListener('wheel', wheel, { passive: false });
    node.addEventListener('keydown', keydown);
    node.addEventListener('dblclick', dbl);
    return {
      destroy() {
        for (const [t, f] of [['pointerdown', down], ['pointermove', move], ['pointerup', up], ['pointercancel', up], ['keydown', keydown], ['dblclick', dbl]] as const)
          node.removeEventListener(t, f as EventListener);
        node.removeEventListener('wheel', wheel);
      },
    };
  }

  return {
    action,
    get shown() {
      return shown;
    },
    get dragging() {
      return dragging;
    },
    /** The thumb eases to new values, except while the user drags it or prefers reduced motion. */
    get anim() {
      return !dragging && !reduced;
    },
  };
}
