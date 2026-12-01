import { onDestroy, untrack } from 'svelte';
import { Drag, WheelAccumulator, clamp01, keyValue, onThumb, rawFraction, wheelPixels } from './faderInput';
import { throttleFrame } from './throttle';

/** After a release or a key/wheel step the local value is kept until the backend has had time to echo it. */
const HOLD_MS = 300;
/**
 * A click on the track (no drag) is sent only after this long (the usual OS double-click interval):
 * a double-click resets to unity and must not send the click position first (a double-click
 * mid-fader would dip the level).
 */
const DBLCLICK_MS = 500;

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
  // A track click waiting for the double-click interval: its value, and the timer that sends it.
  // `clickValue` is set whenever a click is pending (the timer is paused while a new press is down).
  let clickValue: number | null = null;
  let clickTimer: ReturnType<typeof setTimeout> | undefined;
  const stopClickTimer = () => {
    clearTimeout(clickTimer);
    clickTimer = undefined;
  };
  const armClick = () => {
    stopClickTimer();
    clickTimer = setTimeout(() => {
      clickTimer = undefined;
      if (clickValue === null) return;
      emit(clickValue, true);
      hold();
    }, DBLCLICK_MS);
  };
  const hold = () => {
    clearTimeout(holdTimer);
    holdTimer = setTimeout(() => {
      if (!dragging && clickValue === null) draft = null;
    }, HOLD_MS);
  };
  /** Send a value; it also replaces any click that was waiting. Never sends a non-number. */
  const emit = (v: number, now = false) => {
    stopClickTimer();
    clickValue = null;
    if (!Number.isFinite(v)) return;
    send(v);
    if (now) send.flush();
  };
  const step = (v: number, now = false) => {
    draft = v;
    emit(v, now);
    hold();
  };
  onDestroy(() => {
    clearTimeout(holdTimer);
    if (clickValue !== null) emit(clickValue);
    stopClickTimer();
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
    let pointer: number | undefined;
    let jumped = false; // the press landed on the track and moved the value
    let moved = false; // the pointer changed the value since the press
    const wheelAcc = new WheelAccumulator();
    const where = (e: MouseEvent) => {
      const r = node.getBoundingClientRect();
      const size = o.vertical ? r.height : r.width;
      return {
        frac: o.vertical
          ? rawFraction(e.clientY, r.top, size, o.thumb, true)
          : rawFraction(e.clientX, r.left, size, o.thumb, false),
        travel: size - o.thumb,
      };
    };

    /** End the current drag (nothing is left behind: no drag, no capture state, no stale flags). */
    const end = (cancelled: boolean) => {
      drag = null;
      dragging = false;
      if (moved) {
        emit(draft!, true);
        hold();
      } else if (jumped && !cancelled) {
        // Wait out a possible double-click, which resets to unity without this value in between.
        clickValue = draft;
        armClick();
      } else if (clickValue !== null) {
        // a still grab or a cancelled press: the click made before it is still on its way
        draft = clickValue;
        armClick();
      } else if (cancelled) draft = null;
      else hold();
    };

    const down = (e: PointerEvent) => {
      if (e.button !== 0) return;
      if (drag) {
        // Another finger or button is ignored while the first one drags, unless that drag is stuck:
        // the same pointer pressing again, or a pointer that no longer has capture (no up arrived).
        const stuck = e.pointerId === pointer || (!!node.hasPointerCapture && !node.hasPointerCapture(pointer!));
        if (!stuck) return;
        end(true);
      }
      stopClickTimer(); // a new press supersedes the waiting click's timer; end() re-arms or replaces it
      node.setPointerCapture?.(e.pointerId);
      pointer = e.pointerId;
      clearTimeout(holdTimer);
      const { frac, travel } = where(e);
      // On the thumb (or with Shift) the value stays and the drag is relative: no jump, nothing sent.
      const grab = e.shiftKey || onThumb(frac, shown, travel, o.thumb);
      drag = new Drag(shown, frac, e.shiftKey, grab);
      jumped = !grab;
      moved = false;
      dragging = true;
      draft = drag.value;
    };
    const move = (e: PointerEvent) => {
      if (!drag || e.pointerId !== pointer) return;
      const v = drag.move(where(e).frac, e.shiftKey);
      if (v === draft) return;
      draft = v;
      moved = true;
      emit(v);
    };
    const finish = (e: PointerEvent, cancelled: boolean) => {
      if (!drag || e.pointerId !== pointer) return;
      if (e.type === 'pointerup') move(e);
      end(cancelled);
    };
    const up = (e: PointerEvent) => finish(e, false);
    const cancel = (e: PointerEvent) => finish(e, true);

    // The browser only sends wheel events to the control under the pointer, so no hover test is
    // needed. Horizontal scrolls and ctrl+wheel (zoom) are left to the page.
    const wheel = (e: WheelEvent) => {
      if (drag || e.ctrlKey || e.metaKey) return;
      const px = wheelPixels(e.deltaX, e.deltaY, e.deltaMode, e.shiftKey);
      if (!px) return;
      e.preventDefault();
      const d = wheelAcc.push(px, e.shiftKey);
      if (d) step(clamp01(Math.round((shown + d) * 100) / 100));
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

    const listeners: [string, EventListener][] = [
      ['pointerdown', down as EventListener],
      ['pointermove', move as EventListener],
      ['pointerup', up as EventListener],
      ['pointercancel', cancel as EventListener],
      ['lostpointercapture', cancel as EventListener],
      ['keydown', keydown as EventListener],
      ['dblclick', dbl],
    ];
    for (const [t, f] of listeners) node.addEventListener(t, f);
    node.addEventListener('wheel', wheel as EventListener, { passive: false });
    return {
      destroy() {
        for (const [t, f] of listeners) node.removeEventListener(t, f);
        node.removeEventListener('wheel', wheel as EventListener);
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
