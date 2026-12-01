// File drop plumbing. The Rust side emits `file_drop` with the pointer position already in
// CSS pixels (Tauri reports physical pixels; the core divides by the window scale factor),
// so these helpers compare it with `getBoundingClientRect()` values directly.
import { AUDIO_EXTENSIONS } from './dialogs';

/** Index of the rect containing (x, y), or null. Left and top edges are inside, right and bottom outside. */
export function tileIndexAt(x: number, y: number, rects: DOMRect[]): number | null {
  const i = rects.findIndex((r) => x >= r.left && x < r.right && y >= r.top && y < r.bottom);
  return i < 0 ? null : i;
}

/** True for a file name (or path) ending in .mp3, .wav, .ogg or .flac, any case. */
export const validDropExtension = (name: string): boolean => {
  const dot = name.lastIndexOf('.');
  return dot >= 0 && AUDIO_EXTENSIONS.includes(name.slice(dot + 1).toLowerCase());
};
