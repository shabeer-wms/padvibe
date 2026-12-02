import { expect, test, type Page } from '@playwright/test';

declare global {
  interface Window {
    __padvibeDemo: { setState(s: unknown): Promise<void>; menu(id: string): Promise<void> };
  }
}

// The pad features against the demo backend (Main bank): Intro Jingle Q (explicit red), Applause W
// (playing at start), Sting 1 R (choke 1, follow next), Rimshot T (hold, choke 1), Airhorn Y
// (restart), pads 13 empty, 14 a Stop all pad on F.
async function open(page: Page, width = 1280, height = 800) {
  await page.setViewportSize({ width, height });
  await page.goto('/');
  await page.waitForFunction(() => !!window.__padvibeDemo);
  await expect(page.locator('[data-pad="14"]')).toBeVisible();
  await page.addStyleTag({ content: '*{animation:none!important;transition:none!important}' });
}
const tile = (page: Page, i: number) => page.locator(`[data-pad="${i}"]`);
const cls = (page: Page, i: number) => tile(page, i).getAttribute('class');

test('full_colour_tiles_empty_and_stop_all', async ({ page }) => {
  await open(page);
  const bg = (i: number) => tile(page, i).evaluate((e) => getComputedStyle(e).backgroundColor);
  expect(await bg(0)).toBe('rgb(184, 53, 42)'); // explicit #b8352a
  const fills = await Promise.all([1, 2, 3, 4, 5].map(bg));
  expect(new Set(fills).size).toBe(5); // neighbours differ
  expect(await tile(page, 2).locator('.name').evaluate((e) => getComputedStyle(e).color)).toBe('rgb(255, 255, 255)');
  await expect(tile(page, 13)).toContainText('Empty');
  await expect(tile(page, 13)).toContainText('Add audio');
  await expect(tile(page, 13).locator('.hit')).toHaveAttribute('aria-label', 'Add audio to pad 14');
  await expect(tile(page, 14).locator('.stopicon svg')).toBeVisible();
  await page.screenshot({ path: 'test-results/pad-features-grid.png' });
});

test('remaining_time_counts_down_on_a_playing_pad', async ({ page }) => {
  await open(page);
  await expect(tile(page, 1).locator('.time')).toHaveText(/^-\d+:\d\d/);
  // Pad remaining off: counts up again
  await page.evaluate(() => window.__padvibeDemo.setState({ settings: { selectedAudioDeviceName: null, remoteEndpointUrl: '', webhookIntervalMs: 1000, gridColumns: 5, themeMode: 'dark', midiDeviceName: null, bufferFrames: 256, padRemaining: false, globalHotkeys: false } }));
  await expect(tile(page, 1).locator('.time')).toHaveText(/^\d+:\d\d/);
});

test('hold_key_plays_while_held_shift_restarts_escape_panics', async ({ page }) => {
  await open(page);
  await page.keyboard.down('t');
  await expect.poll(() => cls(page, 4)).toMatch(/playing/);
  await page.keyboard.up('t');
  await expect.poll(() => cls(page, 4)).toMatch(/stopped/);

  await page.keyboard.press('Shift+E'); // Laugh Track: Shift starts it from the top too
  await expect.poll(() => cls(page, 2)).toMatch(/playing/);
  await page.keyboard.press('Escape');
  await expect.poll(() => cls(page, 2)).toMatch(/stopped/);
  await expect.poll(() => cls(page, 1)).toMatch(/stopped/);
});

test('stop_all_pad_stops_everything', async ({ page }) => {
  await open(page);
  await expect.poll(() => cls(page, 1)).toMatch(/playing/);
  await tile(page, 14).locator('.hit').click();
  await expect.poll(() => cls(page, 1)).toMatch(/stopped/);
});

test('drag_a_tile_onto_an_empty_one_moves_it_and_onto_a_full_one_swaps', async ({ page }) => {
  await open(page);
  const drag = async (from: number, to: number) => {
    const a = (await tile(page, from).boundingBox())!;
    const b = (await tile(page, to).boundingBox())!;
    await page.mouse.move(a.x + 40, a.y + 50);
    await page.mouse.down();
    await page.mouse.move(a.x + 60, a.y + 60, { steps: 3 });
    await page.mouse.move(b.x + 40, b.y + 50, { steps: 6 });
    await expect(tile(page, to)).toHaveClass(/drop/);
    await page.mouse.up();
  };
  await drag(12, 13); // Typing → the empty slot
  await expect(tile(page, 13).locator('.name')).toHaveText('Typing');
  await expect(tile(page, 12).locator('.name')).toHaveText('Empty');
  await drag(13, 11); // Typing ↔ Bell
  await expect(tile(page, 11).locator('.name')).toHaveText('Typing');
  await expect(tile(page, 13).locator('.name')).toHaveText('Bell');
  await expect.poll(() => cls(page, 11)).not.toMatch(/playing|starting/); // the drop did not play it
});

test('colour_submenu_and_paint_mode', async ({ page }) => {
  await open(page);
  await tile(page, 3).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Colour' }).press('Enter');
  // menus by keyboard: the mouse path to a row crosses submenu rows that open over it
  await page.getByRole('menuitemradio', { name: 'Green' }).press('Enter');
  await expect.poll(() => tile(page, 3).evaluate((e) => getComputedStyle(e).backgroundColor)).toBe('rgb(19, 122, 82)');

  await page.getByRole('button', { name: 'Paint mode' }).click();
  await page.getByRole('radio', { name: 'Indigo' }).click();
  await tile(page, 6).locator('.hit').click();
  await expect.poll(() => tile(page, 6).evaluate((e) => getComputedStyle(e).backgroundColor)).toBe('rgb(52, 70, 176)');
  await expect.poll(() => cls(page, 6)).not.toMatch(/playing|starting/);
  await page.getByRole('button', { name: 'Paint mode' }).click();
});

test('pad_settings_cue_tab', async ({ page }) => {
  await open(page);
  await tile(page, 2).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Pad settings…' }).press('Enter');
  await page.getByRole('tab', { name: 'Cue' }).click();
  await page.locator('[aria-label="Play mode"]').getByRole('button', { name: 'Restart' }).click();
  await expect(page.locator('[aria-label="Play mode"]').getByRole('button', { name: 'Restart' })).toHaveAttribute('aria-pressed', 'true');
  await page.getByLabel('Fade in (ms)').fill('250');
  await page.getByLabel('Fade in (ms)').press('Tab');
  await expect(page.getByLabel('Fade in (ms)')).toHaveValue('250');
  await page.getByRole('button', { name: 'Detect start' }).click();
  await expect(page.getByLabel('Trim start (seconds)')).not.toHaveValue('0');
  expect(Number(await page.locator('.trim line[data-marker=start]').getAttribute('x1'))).toBeGreaterThan(0);
  await page.screenshot({ path: 'test-results/pad-features-cue.png' });
});

test('bank_buttons_and_menu_events', async ({ page }) => {
  await open(page);
  await page.getByRole('button', { name: /^Next bank/ }).click();
  await expect(page.getByRole('tab', { name: 'Podcast' })).toHaveAttribute('aria-selected', 'true');
  await page.getByRole('button', { name: /^Previous bank/ }).click();
  await expect(page.getByRole('tab', { name: 'Main' })).toHaveAttribute('aria-selected', 'true');

  const count = () => page.locator('[data-section=background] [data-pad]').count();
  const n = await count();
  await page.evaluate(() => window.__padvibeDemo.menu('add_background_pad'));
  await expect.poll(count).toBe(n + 1);
});

test('master_stereo_meter_has_l_and_r', async ({ page }) => {
  await open(page);
  await expect(page.locator('aside canvas[data-channel=l].segmented')).toBeVisible();
  await expect(page.locator('aside canvas[data-channel=r].segmented')).toBeVisible();
  await expect(page.locator('aside .ch')).toHaveText(['L', 'R']);
});

for (const width of [1280, 600]) {
  test(`top_bar_popovers_fit_at_${width}px`, async ({ page }) => {
    await open(page, width, width === 600 ? 560 : 720);
    const buttons = ['.chip.status', '[aria-label="Audio output"]', '[aria-label="MIDI input"]', '[aria-label="Open timer window"]', '[aria-label="Settings"]'];
    for (const sel of buttons) {
      const btn = page.locator(`header ${sel}`);
      if (!(await btn.isVisible())) continue;
      await btn.click();
      const pop = page.locator('.pop[role=menu]');
      await expect(pop).toBeVisible();
      const m = await pop.evaluate((el) => {
        const r = el.getBoundingClientRect();
        const items = [...el.children] as HTMLElement[];
        const last = items.at(-1)!;
        el.scrollTop = el.scrollHeight;
        const lr = last.getBoundingClientRect();
        const pr = el.getBoundingClientRect();
        const pad = Math.min(...items.filter((c) => c.offsetWidth > 0 && c.textContent?.trim()).map((c) => {
          const cs = getComputedStyle(c);
          return c.getBoundingClientRect().left - pr.left + parseFloat(cs.paddingLeft) + parseFloat(cs.marginLeft) * 0;
        }));
        return {
          scrollW: el.scrollWidth, clientW: el.clientWidth,
          inViewport: r.top >= 0 && r.left >= 0 && r.right <= innerWidth && r.bottom <= innerHeight,
          lastVisible: lr.bottom <= pr.bottom + 0.5 && lr.top >= pr.top - 0.5,
          inset: pad,
        };
      });
      expect(m.scrollW, `${sel} horizontal overflow`).toBeLessThanOrEqual(m.clientW);
      expect(m.inViewport, `${sel} inside the window`).toBe(true);
      expect(m.lastVisible, `${sel} last item visible`).toBe(true);
      expect(m.inset, `${sel} text inset`).toBeGreaterThanOrEqual(12);
      if (sel.includes('Audio')) await page.screenshot({ path: `test-results/popover-audio-${width}.png` });
      await page.keyboard.press('Escape');
      await expect(pop).toBeHidden();
    }
  });
}
