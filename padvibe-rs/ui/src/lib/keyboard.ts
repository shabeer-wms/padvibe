import type { PadView } from './types';

export type KeyAction =
  | { type: 'play'; i: number }
  | { type: 'stop'; i: number }
  | { type: 'stopAll' };

/**
 * The pad-shortcut label for a key press: the character the layout produces, uppercased
 * (so AZERTY's physical KeyQ reads "A" and Cyrillic or Arabic labels work). Only when the
 * layout gives no letter or digit (Shift+1 is "!", a dead key) does the physical key decide.
 */
export function keyOf(e: KeyboardEvent): string {
  if (/^[\p{L}\p{N}]$/u.test(e.key)) return e.key.toUpperCase();
  const m = /^(?:Key|Digit)(.)$/.exec(e.code ?? '');
  return (m ? m[1] : e.key).toUpperCase();
}

/** An IME is mid-composition: its Enter/Space/letters belong to the input method. */
export const isComposing = (e: KeyboardEvent) => e.isComposing || e.keyCode === 229;

/** Focus is somewhere text is typed; sliders, checkboxes and buttons do not count. */
export const isTypingTarget = (t: Element | null) =>
  !!t?.closest?.(
    'textarea, select, [contenteditable]:not([contenteditable=false]),' +
      ' input:not([type=range],[type=checkbox],[type=radio],[type=button],[type=submit],[type=reset],[type=file],[type=color],[type=image])',
  );

/**
 * Map a key press to a transport action for the current bank's pads.
 * Space stops all, a pad's key plays or pauses it, Shift+key stops it.
 */
export function handleKey(
  e: KeyboardEvent,
  ctx: { editing: boolean; pads: PadView[] },
): KeyAction | null {
  if (ctx.editing || isComposing(e) || e.repeat || e.ctrlKey || e.metaKey || e.altKey) return null;
  if (e.key === ' ') return { type: 'stopAll' };
  const k = keyOf(e);
  const i = ctx.pads.findIndex(
    (p) => p.state !== 'empty' && p.keyboardShortcut?.toUpperCase() === k,
  );
  if (i < 0) return null;
  return { type: e.shiftKey ? 'stop' : 'play', i };
}
