const DECAY = 0.85;
const HOLD_TICKS = 60;
const HOLD_DECAY = 0.95;
const FLOOR = 0.001;
const HOLD_VISIBLE_ABOVE = 0.01;

/** Meter ballistics, ticked once per animation frame (~16 ms) with the latest peak. */
export class MeterBallistics {
  private value = 0;
  private hold = 0;
  private sinceHigh = 0;

  update(peak: number): { value: number; hold: number } {
    this.value = peak > this.value ? peak : this.value * DECAY;
    if (this.value < FLOOR) this.value = 0;

    if (this.value >= this.hold) {
      this.hold = this.value;
      this.sinceHigh = 0;
    } else if (++this.sinceHigh > HOLD_TICKS) {
      this.hold *= HOLD_DECAY;
      if (this.hold < FLOOR) this.hold = 0;
    }
    return { value: this.value, hold: this.hold };
  }
}

export const holdMarkerVisible = (hold: number): boolean => hold > HOLD_VISIBLE_ABOVE;
