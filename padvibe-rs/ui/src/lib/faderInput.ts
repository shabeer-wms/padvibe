// Pure input maths shared by every volume control (FaderControl, VolumeSlider).
// Values are fader positions in [0, 1].

export const clamp01 = (x: number) => Math.min(1, Math.max(0, x));
const snap = (x: number) => Math.round(clamp01(x) * 100) / 100;

/** Shift held: pointer movement counts a quarter. */
export const FINE = 0.25;

/**
 * Where the thumb centre should be for a pointer at `coord` on a control that starts at `start`
 * and is `size` long (both along the travel axis), as 0..1. A vertical control has 1 at the top.
 */
export function pointerFraction(coord: number, start: number, size: number, thumb: number, vertical: boolean): number {
  const travel = size - thumb;
  if (travel <= 0) return 0;
  const f = (coord - start - thumb / 2) / travel;
  return clamp01(vertical ? 1 - f : f);
}

/**
 * One pointer drag. A plain press jumps to the pointer; a Shift press keeps the value and moves at
 * quarter speed. Shift can come and go mid-drag without the value jumping.
 */
export class Drag {
  value: number;
  private fine: boolean;
  private anchorFrac: number;
  private anchorValue: number;
  private last: number;

  constructor(start: number, frac: number, fine: boolean) {
    this.fine = fine;
    this.last = this.anchorFrac = frac;
    this.value = this.anchorValue = fine ? start : frac;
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

/** One wheel event: 1 % (Shift 5 %); scrolling up raises. `null` when there is no movement. */
export function wheelValue(v: number, delta: number, shift: boolean): number | null {
  if (!delta) return null;
  return snap(v + (delta < 0 ? 1 : -1) * (shift ? 0.05 : 0.01));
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
