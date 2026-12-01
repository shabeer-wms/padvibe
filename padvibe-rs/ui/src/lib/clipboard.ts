import { pushNotice } from './stores';

/** Copy `text` and toast the result. Falls back to a hidden textarea where the async API is missing or refused. */
export async function copyText(text: string): Promise<void> {
  let ok = false;
  try {
    await navigator.clipboard.writeText(text);
    ok = true;
  } catch {
    const ta = document.body.appendChild(document.createElement('textarea'));
    ta.value = text;
    ta.setAttribute('readonly', '');
    ta.style.cssText = 'position:fixed;opacity:0;pointer-events:none';
    ta.select();
    try {
      ok = document.execCommand('copy');
    } catch {
      ok = false;
    }
    ta.remove();
  }
  pushNotice(ok ? 'Copied' : 'Could not copy');
}
