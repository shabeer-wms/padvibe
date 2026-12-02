import { describe, expect, it } from 'vitest';
import menuPanelSource from '../components/MenuPanel.svelte?raw';
import { placeMenu, placePopover } from './placeMenu';

const vp = { w: 800, h: 600 };
const point = (x: number, y: number) => ({ left: x, top: y, right: x, bottom: y });

describe('placeMenu', () => {
  it('opens down and to the right of the anchor when there is room', () => {
    expect(placeMenu(point(100, 120), { w: 200, h: 300 }, vp)).toEqual({ left: 100, top: 120 });
  });

  it('flips to the left of the anchor near the right edge', () => {
    expect(placeMenu(point(700, 100), { w: 200, h: 100 }, vp)).toEqual({ left: 500, top: 100 });
  });

  it('flips up so the bottom edge meets the anchor near the bottom edge', () => {
    expect(placeMenu(point(100, 500), { w: 100, h: 300 }, vp)).toEqual({ left: 100, top: 200 });
  });

  it('a submenu opens beside its parent row: right of it, or left of it without room', () => {
    const row = { left: 10, right: 190, top: 50, bottom: 80 };
    expect(placeMenu(row, { w: 150, h: 120 }, vp)).toEqual({ left: 190, top: 50 });
    const edge = { left: 620, right: 790, top: 50, bottom: 80 };
    expect(placeMenu(edge, { w: 150, h: 120 }, vp)).toEqual({ left: 470, top: 50 });
    const low = { left: 10, right: 190, top: 560, bottom: 590 };
    expect(placeMenu(low, { w: 150, h: 120 }, vp).top).toBe(470);
  });

  it('never leaves the viewport, even when the menu is larger than it', () => {
    expect(placeMenu(point(5, 5), { w: 100, h: 100 }, { w: 50, h: 50 })).toEqual({ left: 4, top: 4 });
    const p = placeMenu(point(1, 1), { w: 100, h: 100 }, vp);
    expect(p.left).toBeGreaterThanOrEqual(4);
    expect(p.top).toBeGreaterThanOrEqual(4);
    const q = placeMenu(point(799, 599), { w: 100, h: 100 }, vp);
    expect(q.left + 100).toBeLessThanOrEqual(796);
    expect(q.top + 100).toBeLessThanOrEqual(596);
  });

  it('a menu taller than the viewport is placed at the top margin whatever the anchor', () => {
    // MenuPanel measures the height after CSS max-height (viewport - 8), so h is at most 592 here.
    for (const y of [0, 5, 300, 599]) {
      const p = placeMenu(point(100, y), { w: 100, h: 592 }, vp);
      expect(p.top).toBe(4);
      expect(p.top + 592).toBeLessThanOrEqual(vp.h - 4);
    }
  });

  it('the menu panel caps its own height at the viewport and scrolls (jsdom has no CSS, so read the rule)', () => {
    const rule = /\n  \.menu \{([^}]*)\}/.exec(menuPanelSource)![1];
    expect(rule).toMatch(/max-height:\s*calc\(100vh - 8px\)/);
    expect(rule).toMatch(/overflow-y:\s*auto/);
  });
});

describe('placePopover', () => {
  const btn = { left: 700, right: 730, top: 10, bottom: 40 };

  it('opens below the button with its right edge on the button right edge', () => {
    expect(placePopover(btn, { w: 240, h: 200 }, vp)).toEqual({ left: 490, top: 44 });
  });

  it('flips up when there is no room below', () => {
    const low = { left: 700, right: 730, top: 560, bottom: 590 };
    expect(placePopover(low, { w: 240, h: 200 }, vp)).toEqual({ left: 490, top: 356 });
  });

  it('aligns to the left edge when the right-aligned popover would leave the viewport', () => {
    const near = { left: 10, right: 40, top: 10, bottom: 40 };
    expect(placePopover(near, { w: 240, h: 200 }, vp)).toEqual({ left: 10, top: 44 });
  });

  it('is always clamped inside the viewport', () => {
    const p = placePopover({ left: 790, right: 800, top: 590, bottom: 600 }, { w: 500, h: 700 }, vp);
    expect(p.left).toBeGreaterThanOrEqual(4);
    expect(p.top).toBeGreaterThanOrEqual(4);
  });
});
