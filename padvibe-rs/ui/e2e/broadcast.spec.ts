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
  await expect(status(page)).toHaveText('Off air');
  await page.getByRole('button', { name: 'Go live' }).click();
  const ask = page.getByRole('alertdialog', { name: 'Confirm going live' });
  await expect(ask).toContainText('You are about to go on air');
  await expect(ask).toContainText('Station main');
  await ask.getByRole('button', { name: 'Go on air' }).click();
  await expect(status(page)).toHaveText('Connecting…');
  await expect(status(page)).toHaveText('On air');
  await expect(page.getByLabel('Listeners')).toHaveText('3 listening');
  await expect(page.locator('header')).toContainText('128 kbps MP3');
  await expect(page.getByLabel('Time on air')).toHaveText(/^0:00:0[1-9]$/);

  await demo(page);
  await expect(status(page)).toHaveText('Reconnecting…');
  await expect(page.getByRole('alert')).toContainText('Connection lost');
  await expect(status(page)).toHaveText('On air');

  await page.getByRole('button', { name: 'Stop' }).click();
  await expect(status(page)).toHaveText('Off air');
  // once per session: the next Go live goes straight to connecting
  await page.getByRole('button', { name: 'Go live' }).click();
  await expect(page.getByRole('alertdialog')).toHaveCount(0);
  await expect(status(page)).toHaveText(/Connecting…|On air/);
});

test('a_profile_without_a_password_cannot_go_live', async ({ page }) => {
  await open(page);
  await page.getByRole('group', { name: 'Profiles' }).getByRole('button', { name: /Live show/ }).click();
  await page.getByRole('button', { name: 'Go live' }).click();
  await page.getByRole('button', { name: 'Go on air' }).click();
  await expect(page.locator('.toast')).toContainText('no password');
  await expect(status(page)).toHaveText('Off air');
});

test('new_profile_from_a_preset_saves_tests_and_keeps_the_password_write_only', async ({ page }) => {
  await open(page);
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

  // the mic's meter is drawn: its canvas pixels change between two frames
  const pixels = () =>
    mic.locator('canvas').first().evaluate((c: HTMLCanvasElement) => c.toDataURL());
  const a = await pixels();
  await expect.poll(pixels).not.toBe(a);
  await page.screenshot({ path: 'test-results/broadcast-window.png' });
});

test('main_window_chip_opens_the_broadcast_window_and_pads_have_a_to_air_toggle', async ({ page }) => {
  await open(page, '/');
  const chip = page.getByRole('button', { name: 'Broadcast: Off air' });
  await expect(chip).toBeVisible();
  const [popup] = await Promise.all([page.waitForEvent('popup'), chip.click()]);
  await popup.waitForLoadState();
  expect(popup.url()).toContain('window=broadcast');
  await expect(popup.getByRole('status', { name: 'Stream status' })).toHaveText('Off air');
  await popup.close();

  await page.locator('[data-pad="0"]').click({ button: 'right' });
  const toAir = page.getByRole('menuitemcheckbox', { name: 'To air' });
  await expect(toAir).toHaveAttribute('aria-checked', 'true');
  await toAir.click();
  await page.locator('[data-pad="0"]').click({ button: 'right' });
  await expect(page.getByRole('menuitemcheckbox', { name: 'To air' })).toHaveAttribute('aria-checked', 'false');
  await expect(page.getByRole('slider', { name: 'Intro Jingle air volume' })).toBeVisible();
});
