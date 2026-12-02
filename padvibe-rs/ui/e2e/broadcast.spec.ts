import { expect, test, type Page } from '@playwright/test';

// The Broadcast window (`?window=broadcast`) and the main window's on-air chip against the demo
// backend: a fake stream that connects in 1.2 s, can be dropped (reconnects 1.5 s later), two
// profiles (Station main with a stored password, Live show without), Mic 1 (Scarlett, mono) and
// Studio feed (Dante, stereo 3–4, no signal).
type Demo = { dropStream(): void };
const demo = (page: Page) => page.evaluate(() => (window as unknown as { __padvibeDemo: Demo }).__padvibeDemo.dropStream());

async function open(page: Page, url = '/?window=broadcast') {
  await page.goto(url);
  await page.waitForFunction(() => '__padvibeDemo' in window);
}
const status = (page: Page) => page.getByRole('status', { name: 'Stream status' });

test('go_live_confirms_once_connects_drops_reconnects_and_stops', async ({ page }) => {
  await open(page);
  await expect(status(page)).toHaveText('OFF AIR');
  await page.getByRole('button', { name: 'Go live' }).click();
  const ask = page.getByRole('alertdialog', { name: 'Confirm going live' });
  await expect(ask).toContainText('You are about to go on air');
  await expect(ask).toContainText('Station main');
  await ask.getByRole('button', { name: 'Go on air' }).click();
  await expect(status(page)).toHaveText('CONNECTING');
  await expect(status(page)).toHaveText('LIVE');
  await expect(page.locator('dd[aria-label=Listeners]')).toHaveText('3');
  await expect(page.locator('header')).toContainText('128 kbps MP3');
  await expect(page.getByLabel('Time on air')).toHaveText(/^0:00:0[1-9]$/);

  await demo(page);
  await expect(status(page)).toHaveText('RECONNECTING');
  await expect(page.getByRole('alert')).toContainText('Connection lost');
  await expect(status(page)).toHaveText('LIVE');

  await page.getByRole('button', { name: 'Stop' }).click();
  await expect(status(page)).toHaveText('OFF AIR');
  // once per session: the next Go live goes straight to connecting
  await page.getByRole('button', { name: 'Go live' }).click();
  await expect(page.getByRole('alertdialog')).toHaveCount(0);
  await expect(status(page)).toHaveText(/CONNECTING|LIVE/);
});

test('a_profile_without_a_password_cannot_go_live', async ({ page }) => {
  await open(page);
  await page.getByRole('button', { name: 'Stream settings' }).click();
  await page.getByRole('group', { name: 'Profiles' }).getByRole('button', { name: /Live show/ }).click();
  await page.getByRole('button', { name: 'Go live' }).click();
  await page.getByRole('button', { name: 'Go on air' }).click();
  await expect(page.locator('.toast')).toContainText('no password');
  await expect(status(page)).toHaveText('OFF AIR');
});

test('new_profile_from_a_preset_saves_tests_and_keeps_the_password_write_only', async ({ page }) => {
  await open(page);
  await page.getByRole('button', { name: 'Stream settings' }).click();
  await page.getByRole('button', { name: '+ Add profile' }).click();
  const form = page.getByRole('form', { name: 'Stream profile' });
  await form.getByRole('button', { name: 'Icecast' }).click();
  await expect(form.getByLabel('Port')).toHaveValue('8000');
  await expect(form.getByLabel('Mount')).toHaveValue('/stream');
  await form.getByLabel('Name', { exact: true }).fill('Backup Icecast');
  await form.getByLabel('Server').fill('backup.example.org');

  await form.getByRole('button', { name: 'Test connection' }).click();
  await expect(form.getByRole('status')).toContainText('401');
  await form.getByLabel('Password').fill('hackme');
  await expect(form).toContainText('will replace');
  await form.getByRole('button', { name: 'Test connection' }).click();
  await expect(form.getByRole('status')).toContainText('Connected to backup.example.org:8000/stream');

  await form.getByRole('button', { name: 'Save' }).click();
  await expect(page.getByRole('group', { name: 'Profiles' }).getByRole('button', { name: /Backup Icecast/ })).toHaveAttribute('aria-pressed', 'true');
  await expect(form.getByLabel('Password')).toHaveValue('');
  await expect(form.getByTestId('pw-saved')).toHaveText('saved');
});

test('input_strips_scrollable_channels_no_signal_and_moving_meters', async ({ page }) => {
  await open(page);
  const dante = page.locator('[data-input="2"]');
  await expect(dante.getByRole('status')).toHaveText('No signal');
  const list = dante.getByRole('listbox', { name: 'Input channels' });
  await expect(list.getByRole('option')).toHaveCount(32);
  expect(await list.evaluate((e) => e.scrollHeight > e.clientHeight)).toBe(true);
  await list.getByRole('option', { name: '31–32' }).click();
  await expect(list.getByRole('option', { name: '31–32' })).toHaveAttribute('aria-selected', 'true');

  const mic = page.locator('[data-input="1"]');
  await mic.getByRole('button', { name: 'Mute' }).click();
  await expect(mic.getByRole('button', { name: 'Mute' })).toHaveAttribute('aria-pressed', 'true');
  await mic.getByRole('option', { name: 'Ch 3' }).click();
  await expect(mic.getByRole('option', { name: 'Ch 3' })).toHaveAttribute('aria-selected', 'true');

  // the mic's dB meter is drawn: its canvas pixels change between two frames, and it reads in dB
  await expect(mic.getByRole('meter', { name: 'Mic 1 level' })).toHaveAttribute('aria-valuenow', /^-(\d|[1-5]\d)(\.\d)?$/);
  const pixels = () =>
    mic.locator('canvas').first().evaluate((c: HTMLCanvasElement) => c.toDataURL());
  const a = await pixels();
  await expect.poll(pixels).not.toBe(a);
  await page.screenshot({ path: 'test-results/broadcast-window.png' });
  await mic.screenshot({ path: 'test-results/broadcast-input-strip.png' });
});

test('main_window_chip_opens_the_broadcast_window_and_pads_have_a_to_air_toggle', async ({ page }) => {
  await open(page, '/');
  const chip = page.getByRole('button', { name: 'Broadcast: Off air' });
  await expect(chip).toBeVisible();
  const [popup] = await Promise.all([page.waitForEvent('popup'), chip.click()]);
  await popup.waitForLoadState();
  expect(popup.url()).toContain('window=broadcast');
  await expect(popup.getByRole('status', { name: 'Stream status' })).toHaveText('OFF AIR');
  await popup.close();

  await page.locator('[data-pad="0"]').click({ button: 'right' });
  const toAir = page.getByRole('menuitemcheckbox', { name: 'To air' });
  await expect(toAir).toHaveAttribute('aria-checked', 'true');
  await toAir.click();
  await page.locator('[data-pad="0"]').click({ button: 'right' });
  await expect(page.getByRole('menuitemcheckbox', { name: 'To air' })).toHaveAttribute('aria-checked', 'false');
  await expect(page.getByRole('slider', { name: 'Intro Jingle air volume' })).toBeVisible();
});

test('dashboard_health_graphs_markers_and_log_follow_a_drop_and_reconnect', async ({ page }) => {
  await open(page);
  await page.getByRole('button', { name: 'Go live' }).click();
  await page.getByRole('button', { name: 'Go on air' }).click();
  await expect(status(page)).toHaveText('LIVE');
  await expect(page.locator('dd[aria-label=Throughput]')).toHaveText(/^1[1-4]\d kbps$/);
  await expect(page.locator('dd[aria-label="Data sent"]')).toHaveText(/^\d+ KB$|^\d+\.\d MB$/);
  await expect(page.locator('dd[aria-label=Buffer]')).toHaveText(/^\d+ ms$/);
  await expect(page.locator('dd[aria-label=Reconnects]')).toHaveText('0');

  await demo(page);
  await expect(status(page)).toHaveText('LIVE');
  await expect(page.locator('dd[aria-label=Reconnects]')).toHaveText('1');
  const log = page.getByRole('region', { name: 'Event log' });
  await expect(log.locator('li.error')).toContainText('Connection lost');
  await expect(log.locator('li').last()).toContainText(/Reconnected|Listeners/);
  await expect(log.locator('li time').first()).toHaveText(/^\d\d:\d\d:\d\d$/);
  await expect(page.getByRole('list', { name: 'Overruns and reconnects' }).getByRole('listitem', { name: /^Reconnect at / })).toHaveCount(1);

  // the graphs fill from the events; hovering shows a time and values
  const plot = page.getByRole('img', { name: 'Throughput, last 5 minutes' });
  await expect(plot.locator('path').first()).toHaveAttribute('d', /^M/);
  await plot.hover();
  await expect(plot.getByRole('tooltip')).toHaveText(/\d\d:\d\d:\d\d\s*\d+ kbps/);
  await expect(page.getByRole('figure', { name: 'Listeners' })).toBeVisible();

  // Program clips every 7 s in the demo: the light latches, a click resets it
  const clip = page.getByRole('button', { name: 'Program clip' });
  await expect(clip).toHaveAttribute('aria-pressed', 'true', { timeout: 10_000 });
  await clip.click();
  await expect(clip).toHaveAttribute('aria-pressed', 'false');
  await expect(page.getByRole('meter', { name: 'Program level' })).toHaveAttribute('aria-valuenow', /^-?\d/);
  await page.screenshot({ path: 'test-results/broadcast-dashboard-live.png' });
  await page.locator('.body').evaluate((e) => e.scrollTo(0, e.scrollHeight));
  await page.screenshot({ path: 'test-results/broadcast-dashboard-live-bottom.png' });
});

test('the_log_follows_new_lines_pauses_on_scroll_up_filters_and_clears', async ({ page }) => {
  await open(page);
  const now = Date.now();
  await page.evaluate((now) => {
    const log = Array.from({ length: 60 }, (_, i) => ({ t: now + i * 1000, level: i % 10 === 9 ? 'warn' : 'info', msg: `Line ${i}` }));
    (window as unknown as { __padvibeDemo: { setState(p: unknown): void } }).__padvibeDemo.setState({ broadcast: { log } });
  }, now);
  const region = page.getByRole('region', { name: 'Event log' });
  const list = region.locator('ol');
  await expect(region.locator('li').last()).toHaveText(/Line 59/);
  await expect.poll(() => list.evaluate((e) => e.scrollTop + e.clientHeight >= e.scrollHeight - 4)).toBe(true);

  await list.evaluate((e) => e.scrollTo(0, 0));
  const jump = region.getByRole('button', { name: /Jump to latest/ });
  await expect(jump).toBeVisible();
  await jump.click();
  await expect(jump).toHaveCount(0);

  await region.getByRole('button', { name: 'Warnings' }).click();
  await expect(region.locator('li')).toHaveCount(6);
  await region.getByRole('button', { name: 'All' }).click();
  await region.getByRole('searchbox', { name: 'Search log' }).fill('Line 4');
  await expect(region.locator('li')).toHaveCount(11);
  await region.getByRole('button', { name: 'Clear' }).click();
  await expect(region).toContainText('No events yet');
});

test('the_dashboard_fits_900_by_700_without_horizontal_scroll', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 700 });
  await open(page);
  const overflow = () =>
    page.evaluate(() => [document.documentElement, ...document.querySelectorAll('.win, .body, header')].some((e) => e.scrollWidth > e.clientWidth + 1));
  expect(await overflow()).toBe(false);
  await page.getByRole('button', { name: 'Stream settings' }).click();
  await expect(page.getByRole('complementary', { name: 'Stream settings' })).toBeVisible();
  expect(await overflow()).toBe(false);
  await page.keyboard.press('Escape');
  await page.screenshot({ path: 'test-results/broadcast-dashboard-900.png', fullPage: true });
});
