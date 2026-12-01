export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

const MARGIN = 4;
const clamp = (v: number, size: number, vp: number) =>
  Math.max(MARGIN, Math.min(v, vp - size - MARGIN));

/**
 * Where a menu of `size` goes next to `anchor` (a point as a zero-size box, or the parent row of
 * a submenu): right of the anchor and level with its top, flipped to the left / up when it would
 * run out of the viewport, and always clamped inside it.
 */
export function placeMenu(
  anchor: Box,
  size: { w: number; h: number },
  viewport: { w: number; h: number },
): { left: number; top: number } {
  const left = anchor.right + size.w + MARGIN > viewport.w ? anchor.left - size.w : anchor.right;
  const top = anchor.top + size.h + MARGIN > viewport.h ? anchor.bottom - size.h : anchor.top;
  return { left: clamp(left, size.w, viewport.w), top: clamp(top, size.h, viewport.h) };
}
