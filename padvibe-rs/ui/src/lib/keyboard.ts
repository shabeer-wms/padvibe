import type { PadView } from './types';

export type KeyAction =
  | { type: 'play'; i: number }
  | { type: 'restart'; i: number }
  | { type: 'stopAll' }
  | { type: 'panic' };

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
 * Focus is on a control that Space and Enter activate (a button, a menu row, a link): they belong
 * to it, not to the window. Sliders do nothing with Space, and an element marked `data-space-stops`
 * (a pad tile's click target) keeps Space as "stop all".
 */
export const isActivatableTarget = (t: EventTarget | null) => {
  const c = (t as Element | null)?.closest?.(
    'button, [role=button], [role=menuitem], [role=menuitemcheckbox], [role=menuitemradio], a[href], summary, select',
  );
  return !!c && !c.matches('[data-space-stops]');
};

/**
 * Map a key press to a transport action for the current bank's pads.
 * Space stops all, Esc is the panic stop (Cmd/Ctrl+[ and ] belong to the native menu), a pad's key triggers it (its play mode decides what that does) and Shift+key restarts it.
 * Space and Enter on a focused control are that control's (pad keys, Shift+key and Esc still work
 * from anywhere outside text entry).
 */
export function handleKey(
  e: KeyboardEvent,
  ctx: { editing: boolean; pads: PadView[] },
): KeyAction | null {
  if (ctx.editing || isComposing(e) || e.repeat || e.ctrlKey || e.metaKey || e.altKey) return null;
  if (e.key === 'Escape') return { type: 'panic' };
  if (e.key === ' ') return isActivatableTarget(e.target) ? null : { type: 'stopAll' };
  if (e.key === 'Enter' && isActivatableTarget(e.target)) return null;
  const i = padForKey(e, ctx.pads);
  if (i < 0) return null;
  return { type: e.shiftKey ? 'restart' : 'play', i };
}

const padForKey = (e: KeyboardEvent, pads: PadView[]) => {
  const k = keyOf(e);
  // a stopAll pad has no file (the core reports it empty) but its key works
  return pads.findIndex(
    (p) => (p.state !== 'empty' || p.kind === 'stopAll') && p.keyboardShortcut?.toUpperCase() === k,
  );
};

/** Key-up of a `hold` pad's key: release it. Other pads ignore key-up (no IPC). */
export function handleKeyUp(e: KeyboardEvent, ctx: { editing: boolean; pads: PadView[] }): number | null {
  if (ctx.editing || isComposing(e)) return null;
  const i = padForKey(e, ctx.pads);
  return i >= 0 && ctx.pads[i].playMode === 'hold' ? i : null;
}
