import type { PadView } from './types';

export type KeyAction =
  | { type: 'play'; i: number }
  | { type: 'stop'; i: number }
  | { type: 'stopAll' };

/** The key as typed without Shift: letters and digits come from `code`, so Shift+1 still reads "1". */
export function keyOf(e: KeyboardEvent): string {
  const m = /^(?:Key|Digit)(.)$/.exec(e.code ?? '');
  return (m ? m[1] : e.key).toLowerCase();
}

/**
 * Map a key press to a transport action for the current bank's pads.
 * Space stops all, a pad's key plays or pauses it, Shift+key stops it.
 */
export function handleKey(
  e: KeyboardEvent,
  ctx: { editing: boolean; pads: PadView[] },
): KeyAction | null {
  if (ctx.editing || e.repeat || e.ctrlKey || e.metaKey || e.altKey) return null;
  if (e.key === ' ') return { type: 'stopAll' };
  const k = keyOf(e);
  const i = ctx.pads.findIndex(
    (p) => p.state !== 'empty' && p.keyboardShortcut?.toLowerCase() === k,
  );
  if (i < 0) return null;
  return { type: e.shiftKey ? 'stop' : 'play', i };
}
