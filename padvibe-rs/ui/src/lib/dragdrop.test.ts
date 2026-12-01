import { describe, expect, it } from 'vitest';
import { tileIndexAt, validDropExtension } from './dragdrop';

const rect = (left: number, top: number, w: number, h: number) =>
  ({ left, top, right: left + w, bottom: top + h, width: w, height: h }) as DOMRect;

describe('tileIndexAt', () => {
  const rects = [rect(0, 0, 100, 100), rect(110, 0, 100, 100), rect(0, 110, 100, 100)];

  it('returns the index of the rect under the pointer, or null in a gap or outside', () => {
    expect(tileIndexAt(10, 10, rects)).toBe(0);
    expect(tileIndexAt(150, 50, rects)).toBe(1);
    expect(tileIndexAt(50, 150, rects)).toBe(2);
    expect(tileIndexAt(105, 50, rects)).toBeNull();
    expect(tileIndexAt(500, 500, rects)).toBeNull();
    expect(tileIndexAt(10, 10, [])).toBeNull();
  });

  it('treats left and top as inside, right and bottom as outside', () => {
    expect(tileIndexAt(0, 0, rects)).toBe(0);
    expect(tileIndexAt(100, 50, rects)).toBeNull();
  });
});

describe('validDropExtension', () => {
  it('accepts mp3 wav ogg flac in any case and rejects the rest', () => {
    for (const n of ['a.mp3', 'a.WAV', '/x/y.Ogg', 'C:\\x\\clip.flac', 'ക.mp3']) expect(validDropExtension(n)).toBe(true);
    for (const n of ['a.txt', 'a.mp3.exe', 'mp3', 'wav', '', 'a.m4a', '.']) expect(validDropExtension(n)).toBe(false);
  });
});
