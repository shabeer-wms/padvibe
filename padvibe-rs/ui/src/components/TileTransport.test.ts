import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import TileTransport from './TileTransport.svelte';

let comp: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
});

function pill(props: { stopped?: boolean; narrow?: boolean } = {}) {
  const h = { onrestart: vi.fn(), onskip: vi.fn(), onstop: vi.fn() };
  comp = mount(TileTransport, { target: document.body, props: { stopped: false, ...props, ...h } });
  flushSync();
  const buttons = [...document.body.querySelectorAll<HTMLButtonElement>('button')];
  return { ...h, buttons, labels: buttons.map((b) => b.getAttribute('aria-label')) };
}

describe('TileTransport', () => {
  it('shows restart, back, forward and stop', () => {
    expect(pill().labels).toEqual(['Restart', 'Back 5 seconds', 'Forward 5 seconds', 'Stop']);
  });

  it('keeps only restart and stop when narrow', () => {
    expect(pill({ narrow: true }).labels).toEqual(['Restart', 'Stop']);
  });

  it('disables stop and nothing else when the pad is stopped', () => {
    const { buttons } = pill({ stopped: true });
    expect(buttons.filter((b) => b.disabled).map((b) => b.getAttribute('aria-label'))).toEqual(['Stop']);
  });

  it('every button has an aria-label and a matching title, and is a real button', () => {
    for (const narrow of [false, true]) {
      const { buttons } = pill({ narrow });
      for (const b of buttons) {
        expect(b.getAttribute('aria-label')).toBeTruthy();
        expect(b.title).toBe(b.getAttribute('aria-label'));
        expect(b.type).toBe('button');
      }
      unmount(comp!);
      document.body.innerHTML = '';
    }
  });

  it('each button calls its handler', () => {
    const p = pill();
    p.buttons.forEach((b) => b.click());
    expect(p.onrestart).toHaveBeenCalledOnce();
    expect(p.onskip.mock.calls).toEqual([[-5], [5]]);
    expect(p.onstop).toHaveBeenCalledOnce();
  });
});
