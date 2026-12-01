import { readable } from 'svelte/store';

/** Bumps when the theme changes (data-theme or the OS scheme) so canvases redraw in new colors. */
export const themeEpoch = readable(0, (set) => {
  let n = 0;
  const bump = () => set(++n);
  const mo = new MutationObserver(bump);
  mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });
  const mq = window.matchMedia?.('(prefers-color-scheme: light)');
  mq?.addEventListener('change', bump);
  return () => {
    mo.disconnect();
    mq?.removeEventListener('change', bump);
  };
});

/** Resolved value of a CSS custom property on `el` (var() references already substituted). */
export const cssVar = (el: Element, name: string) => getComputedStyle(el).getPropertyValue(name).trim();

/** Size the backing store for the device pixel ratio and return a cleared, CSS-pixel context. */
export function fitCanvas(c: HTMLCanvasElement, w: number, h: number) {
  const dpr = window.devicePixelRatio || 1;
  c.width = Math.round(w * dpr);
  c.height = Math.round(h * dpr);
  const ctx = c.getContext('2d');
  ctx?.setTransform(dpr, 0, 0, dpr, 0, 0);
  return ctx;
}
