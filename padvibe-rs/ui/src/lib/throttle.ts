/**
 * At most one call per animation frame, with the newest arguments. `flush()` sends a pending
 * call right away (slider release, dialog close) so the final value is never dropped.
 */
export function throttleFrame<A extends unknown[]>(fn: (...a: A) => void) {
  let pending: A | null = null;
  let raf = 0;
  const run = () => {
    raf = 0;
    const a = pending;
    pending = null;
    if (a) fn(...a);
  };
  const throttled = (...a: A) => {
    pending = a;
    raf ||= requestAnimationFrame(run);
  };
  throttled.flush = () => {
    if (raf) cancelAnimationFrame(raf);
    run();
  };
  return throttled;
}
