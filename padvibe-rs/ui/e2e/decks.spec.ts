import { expect, test, type Page } from '@playwright/test';

// The Deck window (`?window=decks`) against the demo backend: deck 1 holds "Sunrise Theme" from the
// Morning playlist, deck 2 "Night Drive" from Evening; auto-next on, 3000 ms crossfade.
type Demo = { fileDrop(paths: string[], x: number, y: number): Promise<void> };

async function open(page: Page) {
  await page.goto('/?window=decks');
  await page.waitForFunction(() => '__padvibeDemo' in window);
  await expect(page.locator('[data-deck="1"]')).toBeVisible();
}
const deck = (page: Page, i: number) => page.locator(`[data-deck="${i}"]`);
const titles = (page: Page, i: number) => deck(page, i).locator('li.item .t').allTextContents();

test('play_advances_the_position_and_pause_stops_it', async ({ page }) => {
  await open(page);
  const pos = deck(page, 0).getByLabel('Deck 1 position');
  await expect(pos).toHaveText('0:00');
  await page.getByRole('button', { name: 'Play deck 1' }).click();
  await expect(pos).not.toHaveText('0:00', { timeout: 3000 });
  await page.getByRole('button', { name: 'Pause deck 1' }).click();
  const at = await pos.textContent();
  await page.waitForTimeout(1200);
  await expect(pos).toHaveText(at!);
  await page.screenshot({ path: 'test-results/deck-window.png' });
});

test('routing_toggles_and_the_crossfader_reset', async ({ page }) => {
  await open(page);
  const air = deck(page, 1).getByRole('button', { name: 'To air' });
  await expect(air).toHaveAttribute('aria-pressed', 'true');
  await air.click();
  await expect(air).toHaveAttribute('aria-pressed', 'false');
  const xf = page.getByRole('slider', { name: 'Crossfader' });
  await xf.fill('90');
  await expect(xf).toHaveValue('90');
  await xf.dblclick();
  await expect(xf).toHaveValue('50');
  const auto = page.getByRole('switch', { name: 'Auto-next' });
  await auto.click();
  await expect(auto).toHaveAttribute('aria-checked', 'false');
});

test('drag_a_row_to_reorder_and_double_click_to_load', async ({ page }) => {
  await open(page);
  expect(await titles(page, 0)).toEqual(['Sunrise Theme', 'Coffee Run', 'Traffic Update Bed', 'ഉദയം']);
  const rows = deck(page, 0).locator('li.item');
  await rows.nth(0).dragTo(rows.nth(2));
  await expect.poll(() => titles(page, 0)).toEqual(['Coffee Run', 'Traffic Update Bed', 'Sunrise Theme', 'ഉദയം']);
  await rows.nth(3).dblclick();
  await expect(deck(page, 0).getByTestId('deck-title')).toHaveText('ഉദയം');
});

test('files_dropped_on_a_playlist_are_appended', async ({ page }) => {
  await open(page);
  const box = (await deck(page, 1).locator('ol.items').boundingBox())!;
  await page.evaluate(
    ([x, y]) => (window as unknown as { __padvibeDemo: Demo }).__padvibeDemo.fileDrop(['/drop/Late Show.mp3', '/drop/notes.txt'], x, y),
    [box.x + box.width / 2, box.y + box.height - 8],
  );
  await expect.poll(() => titles(page, 1)).toEqual(['Night Drive', 'شروق', 'Slow Burn', 'Late Show']);
  await expect(page.locator('.toast')).toContainText('Skipped 1 unsupported file');
});
