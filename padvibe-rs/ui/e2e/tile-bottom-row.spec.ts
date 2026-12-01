import { expect, test, type Page } from '@playwright/test';
import type { PadView } from '../src/lib/types';

declare global {
  interface Window {
    __padvibeDemo: { setState(s: unknown): Promise<void> };
  }
}

// Real layout: the time label of a pad tile is never clipped (its content is never wider than its
// box), whatever the tile width, the length of the time strings or the transport state.
const DURATIONS = [
  { label: '0:12', seconds: 12 },
  { label: '10:00', seconds: 600 },
  { label: '62:05', seconds: 3725 },
];
// tiles come out about 185, 180, 178, 202, 222, 234 and 262 px wide: both sides of every threshold
const VIEWPORTS = [800, 1100, 1280, 1400, 1500, 1560, 1700];

const pad = (i: number, state: PadView['state'], durationSeconds: number, positionSeconds = 0): PadView => ({
  name: `Pad ${i}`, path: `/samples/pad-${i}.wav`, color: i, isLooping: i === 0, keyboardShortcut: 'qwe'[i] ?? null,
  midiNote: null, volume: 1, isBackground: false, faderId: null, deviceName: null, outputChannels: null,
  filterType: 'none', filterFrequency: 20000, state, positionSeconds, durationSeconds,
});

async function open(page: Page, width: number, seconds: number) {
  await page.setViewportSize({ width, height: 720 });
  await page.goto('/');
  await page.waitForFunction(() => !!window.__padvibeDemo);
  // Positions 25 s before the end: the longest m:ss strings the pad will show while the test runs.
  const near = Math.max(0, seconds - 25);
  const pads = [pad(0, 'stopped', seconds), pad(1, 'playing', seconds, near), pad(2, 'paused', seconds, near)];
  await page.evaluate((p) => window.__padvibeDemo.setState({ banks: [{ id: 'b', name: 'Main', pads: p }], activeBank: 0 }), pads as never);
  await page.evaluate(() => document.fonts.load('400 11px "JetBrains Mono"', '0123456789:/ '));
  await page.evaluate(() => document.fonts.ready);
  await expect(page.locator('[data-pad="2"]')).toBeVisible();
  await page.addStyleTag({ content: '*{animation:none!important;transition:none!important}' });
}

/** What the row looks like: the label, whether it is cut, and whether it collides with the pill. */
const probe = (page: Page, i: number) =>
  page.locator(`[data-pad="${i}"]`).evaluate((tile) => {
    const t = tile.querySelector<HTMLElement>('.time')!;
    const pill = tile.querySelector<HTMLElement>('.cluster');
    const row = tile.querySelector<HTMLElement>('.bottom')!;
    const tr = t.getBoundingClientRect();
    return {
      tile: Math.round(tile.getBoundingClientRect().width),
      text: t.textContent,
      scrollWidth: t.scrollWidth,
      clientWidth: t.clientWidth,
      buttons: pill ? pill.querySelectorAll('button').length : 0,
      timeToPill: pill ? pill.getBoundingClientRect().left - tr.right : null,
      rowOverflow: row.scrollWidth - row.clientWidth,
      timeInsideRow: tr.right <= row.getBoundingClientRect().right,
    };
  });

for (const width of VIEWPORTS) {
  for (const d of DURATIONS) {
    test(`the time is never clipped: ${d.label} at a ${width} px window`, async ({ page }, info) => {
      await open(page, width, d.seconds);
      const seen: string[] = [];

      const check = (where: string, r: Awaited<ReturnType<typeof probe>>) => {
        seen.push(`${where}: tile ${r.tile}px "${r.text}" ${r.buttons} buttons`);
        expect(r.scrollWidth, `${where} (${r.text}) is clipped`).toBeLessThanOrEqual(r.clientWidth);
        expect(r.rowOverflow, `${where}: the row overflows`).toBeLessThanOrEqual(0);
        expect(r.timeInsideRow, `${where}: the label leaves the row`).toBe(true);
        // time -> spacer -> pill is two 6 px gaps
        if (r.timeToPill !== null) expect(r.timeToPill, `${where}: the label touches the pill`).toBeGreaterThanOrEqual(11);
      };

      const stopped = await probe(page, 0);
      check('stopped', stopped);
      expect(stopped.buttons).toBe(0);

      // a raw mouse move: locator.hover() waits for a "stable" box, which WebKit under load never reports
      const box = (await page.locator('[data-pad="0"]').boundingBox())!;
      await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
      const hovered = await probe(page, 0);
      check('stopped, hovered', hovered);
      expect(hovered.text, 'hover must not change the label').toBe(stopped.text);
      expect(hovered.buttons, 'the pill shows on hover').toBeGreaterThan(0);
      await page.mouse.move(0, 0);

      check('playing', await probe(page, 1));
      check('paused', await probe(page, 2));
      info.annotations.push({ type: 'rows', description: seen.join(' | ') });
    });
  }
}
