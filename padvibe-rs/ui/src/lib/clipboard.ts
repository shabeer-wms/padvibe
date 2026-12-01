import { pushNotice } from './stores';

/** Copy `text` and toast the result. Falls back to a hidden textarea where the async API is missing or refused. */
export async function copyText(text: string): Promise<void> {
  let ok = false;
  try {
    await navigator.clipboard.writeText(text);
    ok = true;
  } catch {
    // Inside the open dialog, so the Modal's focus pull-back does not steal focus on select().
    const host =
      [...document.querySelectorAll<HTMLElement>('[role="dialog"]')].filter((d) => !d.closest('[inert]')).at(-1) ??
      document.body;
    const prev = document.activeElement as HTMLElement | null;
    const ta = host.appendChild(document.createElement('textarea'));
    ta.value = text;
    ta.setAttribute('readonly', '');
    ta.style.cssText = 'position:fixed;opacity:0;pointer-events:none';
    ta.focus({ preventScroll: true });
    ta.select();
    try {
      ok = document.execCommand('copy');
    } catch {
      ok = false;
    }
    ta.remove();
    prev?.focus?.({ preventScroll: true });
  }
  pushNotice(ok ? 'Copied' : 'Could not copy');
}
