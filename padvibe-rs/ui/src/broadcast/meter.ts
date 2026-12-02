// dB meter maths for the Broadcast dashboard. Levels arrive as linear peaks 0..1 (dBFS = 20·log10);
// a linear bar makes a -30 dBFS microphone look empty, so every broadcast meter draws in dB.

export const DB_FLOOR = -60;
/** ≈ -0.01 dBFS: a sample at full scale. */
export const CLIP_LIN = 0.999;
export const HOLD_MS = 1500;
const FALL_DB_PER_S = 24;

export const toDb = (lin: number) => (lin > 0 ? Math.max(DB_FLOOR, 20 * Math.log10(lin)) : DB_FLOOR);
/** Position 0..1 of a dB value on the -60..0 scale. */
export const dbFrac = (db: number) => (Math.min(0, Math.max(DB_FLOOR, db)) - DB_FLOOR) / -DB_FLOOR;
/** Segment colour zone: green below -18, yellow to -6, red above. */
export const zone = (db: number): 'ok' | 'hot' | 'over' => (db < -18 ? 'ok' : db < -6 ? 'hot' : 'over');
export const fmtDb = (db: number) => (db <= DB_FLOOR ? '-∞' : db.toFixed(1));

/** Instant rise, 24 dB/s fall; the hold line keeps the highest value for 1.5 s, then falls. */
export class DbBallistics {
  db = DB_FLOOR;
  hold = DB_FLOOR;
  private holdAt = 0;
  private last = -1;

  /** `lin`: the highest linear peak since the previous call; `now` in ms. */
  update(lin: number, now: number) {
    const dt = this.last < 0 ? 0 : (now - this.last) / 1000;
    this.last = now;
    const target = toDb(lin);
    this.db = target >= this.db ? target : Math.max(target, this.db - FALL_DB_PER_S * dt);
    if (this.db >= this.hold) {
      this.hold = this.db;
      this.holdAt = now;
    } else if (now - this.holdAt > HOLD_MS) {
      this.hold = Math.max(this.db, this.hold - 2 * FALL_DB_PER_S * dt);
    }
    return this;
  }

  get idle() {
    return this.db <= DB_FLOOR && this.hold <= DB_FLOOR;
  }
}
