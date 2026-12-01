// Pure input maths shared by every volume control (FaderControl, VolumeSlider).
// Values are fader positions in [0, 1].
import { clamp01 } from './taper';

export { clamp01 };
const snap = (x: number) => Math.round(clamp01(x) * 100) / 100;

/** Shift held: pointer movement counts a quarter. */
export const FINE = 0.25;

/**
 * Where the thumb centre should be for a pointer at `coord` on a control that starts at `start`
 * and is `size` long (both along the travel axis), as a fraction of the travel: 0 at the start,
 * 1 at the end (a vertical control has 1 at the top). Not clamped: beyond the control it is
 * below 0 or above 1.
 */
export function rawFraction(coord: number, start: number, size: number, thumb: number, vertical: boolean): number {
  const travel = size - thumb;
  if (travel <= 0) return 0;
  const f = (coord - start - thumb / 2) / travel;
  return vertical ? 1 - f : f;
}

/** `rawFraction`, clamped to 0..1. */
export const pointerFraction = (...a: Parameters<typeof rawFraction>) => clamp01(rawFraction(...a));

/** Whether a press at `frac` (raw) lands on the thumb of a control at value `v`; `travel` is in px. */
export const onThumb = (frac: number, v: number, travel: number, thumb: number) =>
  Math.abs(frac - v) * travel <= thumb / 2;

/**
 * One pointer drag. A press on the track jumps to the pointer. A press on the thumb (or with Shift)
 * keeps the value and moves with the pointer's movement only (`relative`), so grabbing the thumb
 * off-centre never nudges it. Shift moves at quarter speed and can come and go mid-drag without
 * the value jumping. Fractions are raw (not clamped): the value is, so a drag from the edge of the
 * thumb still reaches the ends.
 */
export class Drag {
  value: number;
  private fine: boolean;
  private anchorFrac: number;
  private anchorValue: number;
  private last: number;

  constructor(start: number, frac: number, fine: boolean, relative = fine) {
    this.fine = fine;
    // a track press past an end jumps to the end: later moves count from the end, not the overhang
    this.last = this.anchorFrac = relative ? frac : clamp01(frac);
    this.value = this.anchorValue = relative ? start : clamp01(frac);
  }

  move(frac: number, fine: boolean): number {
    if (fine !== this.fine) {
      this.fine = fine;
      this.anchorValue = this.value;
      this.anchorFrac = this.last;
    }
    this.last = frac;
    return (this.value = clamp01(this.anchorValue + (frac - this.anchorFrac) * (fine ? FINE : 1)));
  }
}

const LINE_PX = 40;
const PAGE_PX = 400;
/** Vertical wheel travel (px, down positive) that counts as one step. */
const STEP_PX = 40;
/** Without wheel events for this long the leftover of a gesture is forgotten. */
const WHEEL_IDLE_MS = 150;

/**
 * A wheel event as vertical pixels (lines and pages scaled), 0 when it should not count: no
 * movement, or mostly horizontal. With Shift some systems report the vertical wheel as horizontal.
 */
export function wheelPixels(dx: number, dy: number, mode: number, shift: boolean): number {
  if (shift && !dy) [dx, dy] = [0, dx];
  if (!dy || Math.abs(dx) > Math.abs(dy)) return 0;
  return dy * (mode === 1 ? LINE_PX : mode === 2 ? PAGE_PX : 1);
}

/**
 * Turns wheel pixels into position changes: 1 % per 40 px (Shift 5 %), small deltas (trackpads)
 * accumulate, a change of direction or a pause (150 ms) drops the leftover, and one event moves at most 10 %.
 * Scrolling up (negative) raises.
 */
export class WheelAccumulator {
  private acc = 0;
  private at = -Infinity;

  push(px: number, shift: boolean, now = Date.now()): number {
    if (now - this.at > WHEEL_IDLE_MS || Math.sign(px) !== Math.sign(this.acc)) this.acc = 0;
    this.at = now;
    this.acc += px;
    const steps = Math.trunc(this.acc / STEP_PX);
    if (!steps) return 0;
    this.acc -= steps * STEP_PX;
    const d = -steps * (shift ? 0.05 : 0.01);
    return Math.max(-0.1, Math.min(0.1, Math.round(d * 100) / 100));
  }
}

/**
 * Arrows 1 % (Shift 5 %), PageUp/PageDown 10 %, Home 0, End 1; `null` for other keys.
 * In a menu (`menu`) the slider keeps Left/Right/Page keys and leaves Up/Down/Home/End to the menu.
 */
export function keyValue(key: string, shift: boolean, v: number, menu = false): number | null {
  const up = key === 'ArrowUp' || key === 'ArrowRight';
  const down = key === 'ArrowDown' || key === 'ArrowLeft';
  if (menu && (key === 'ArrowUp' || key === 'ArrowDown' || key === 'Home' || key === 'End')) return null;
  if (up || down) return snap(v + (up ? 1 : -1) * (shift ? 0.05 : 0.01));
  if (key === 'PageUp') return snap(v + 0.1);
  if (key === 'PageDown') return snap(v - 0.1);
  if (key === 'Home') return 0;
  if (key === 'End') return 1;
  return null;
}
