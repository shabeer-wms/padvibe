import { afterEach, describe, expect, it, vi } from 'vitest';
import { throttleFrame } from './throttle';

describe('throttleFrame', () => {
  const frames: FrameRequestCallback[] = [];
  vi.spyOn(globalThis, 'requestAnimationFrame').mockImplementation((cb) => frames.push(cb));
  vi.spyOn(globalThis, 'cancelAnimationFrame').mockImplementation(() => frames.splice(0));
  afterEach(() => frames.splice(0));

  it('coalesces calls within a frame to the newest arguments', () => {
    const fn = vi.fn();
    const t = throttleFrame(fn);
    t(1);
    t(2);
    t(3);
    expect(fn).not.toHaveBeenCalled();
    frames.splice(0).forEach((cb) => cb(0));
    expect(fn.mock.calls).toEqual([[3]]);
    t(4);
    frames.splice(0).forEach((cb) => cb(0));
    expect(fn.mock.calls).toEqual([[3], [4]]);
  });

  it('flush sends the pending call now, once, and only if there is one', () => {
    const fn = vi.fn();
    const t = throttleFrame(fn);
    t.flush();
    expect(fn).not.toHaveBeenCalled();
    t(7);
    t.flush();
    expect(fn.mock.calls).toEqual([[7]]);
    frames.splice(0).forEach((cb) => cb(0));
    t.flush();
    expect(fn.mock.calls).toEqual([[7]]);
  });
});
