import { expect, test, type Locator, type Page } from '@playwright/test';

// Real-engine checks of the analog-style faders: the transform maths puts the thumb where the value
// says, the drag shows a dB bubble and wins over MIDI, and a MIDI sweep is followed in many small steps.
declare global {
  interface Window {
    __volumeCalls: number[];
    __padvibeDemo: { midiCc(cc: number, v: number): void; midiSweep(cc: number, a: number, b: number, ms: number): Promise<void> };
  }
}

async function open(page: Page) {
  await page.goto('/');
  await expect(page.getByRole('slider', { name: 'Music volume' })).toBeVisible();
  await page.waitForFunction(() => !!window.__padvibeDemo);
}
const box = async (l: Locator) => (await l.boundingBox())!;
const now = (l: Locator) => l.evaluate((e) => Number(e.getAttribute('aria-valuenow')));

test('the_vertical_thumb_sits_at_the_ends_of_the_travel_and_the_drag_shows_a_db_bubble', async ({ page }) => {
  await open(page);
  const fader = page.getByRole('slider', { name: 'Music volume' });
  const thumb = fader.locator('.thumb');
  await page.evaluate(() => window.__padvibeDemo.midiCc(7, 127));
  await expect.poll(() => now(fader)).toBe(100);
  await expect.poll(async () => Math.abs((await box(thumb)).y - (await box(fader)).y)).toBeLessThan(1);
  await page.evaluate(() => window.__padvibeDemo.midiCc(7, 0));
  await expect.poll(() => now(fader)).toBe(0);
  await expect
    .poll(async () => Math.abs((await box(thumb)).y + (await box(thumb)).height - ((await box(fader)).y + (await box(fader)).height)))
    .toBeLessThan(1);

  const b = await box(fader);
  await page.mouse.move(b.x + 12, b.y + b.height / 2);
  await page.mouse.down();
  await expect(fader.locator('.bubble')).toHaveText(/^-18\.\d dB$|^-1[78]\.\d dB$/);
  await page.mouse.move(b.x + 12, b.y + 5);
  await expect(fader.locator('.bubble')).toHaveText('0.0 dB');
  await page.mouse.up();
  await expect(fader.locator('.bubble')).toHaveCount(0);
  await expect.poll(() => now(fader)).toBe(100);
});

test('a_horizontal_thumb_stays_inside_the_slider_at_both_ends', async ({ page }) => {
  await open(page);
  await page.locator('[data-pad="0"]').click({ button: 'right' });
  const slider = page.locator('[role=menu]').getByRole('slider', { name: 'Intro Jingle volume', exact: true });
  await slider.focus();
  for (let i = 0; i < 12; i++) await page.keyboard.press('PageDown');
  await expect.poll(() => now(slider)).toBe(0);
  const thumb = slider.locator('.thumb');
  expect(Math.abs((await box(thumb)).x - (await box(slider)).x)).toBeLessThan(1);
  for (let i = 0; i < 12; i++) await page.keyboard.press('PageUp');
  await expect.poll(() => now(slider)).toBe(100);
  await expect
    .poll(async () => Math.abs((await box(thumb)).x + (await box(thumb)).width - ((await box(slider)).x + (await box(slider)).width)))
    .toBeLessThan(1);
});

test('the_fader_follows_a_midi_sweep_in_small_steps_and_the_mouse_wins_while_it_is_held', async ({ page }) => {
  await open(page);
  const fader = page.getByRole('slider', { name: 'Voice volume' }); // CC 9
  await page.evaluate(() => window.__padvibeDemo.midiCc(9, 0));
  await expect.poll(() => now(fader)).toBe(0);

  // count the value changes the fader draws during a 1 s, 127-step sweep (frame rate independent)
  const changes = await page.evaluate(async () => {
    const el = document.querySelector('[aria-label="Voice volume"]')!;
    let n = 0;
    new MutationObserver(() => n++).observe(el, { attributes: true, attributeFilter: ['aria-valuenow'] });
    await window.__padvibeDemo.midiSweep(9, 0, 127, 1000);
    await new Promise((r) => setTimeout(r, 200));
    return n;
  });
  // snapshots are coalesced to about 30 a second (the unit tests pin the rate): many small follow
  // steps, not one jump and not one per CC step
  expect(changes).toBeGreaterThan(10);
  expect(changes).toBeLessThan(100);
  await expect.poll(() => now(fader)).toBe(100);

  // hold the fader at 50 %: MIDI cannot move it until the button is released
  const b = await box(fader);
  await page.mouse.move(b.x + 12, b.y + b.height / 2);
  await page.mouse.down();
  const held = await now(fader);
  await page.evaluate(() => window.__padvibeDemo.midiCc(9, 0));
  await page.waitForTimeout(150);
  expect(await now(fader)).toBe(held);
  await page.mouse.up();
  await page.waitForTimeout(1100); // a click on the track is sent after the double-click interval (500 ms)
  expect(await now(fader)).toBe(held); // last writer wins: the press wrote its value after the CC
  await page.evaluate(() => window.__padvibeDemo.midiCc(9, 127)); // and MIDI moves it again, no lock-out
  await expect.poll(() => now(fader)).toBe(100);
});

/** Records the volumes sent to the engine (the demo's IPC) for a fader command. */
const record = (page: Page, cmd: string) =>
  page.evaluate((c) => {
    type Internals = { invoke: (cmd: string, args?: { volume?: number }, ...r: unknown[]) => Promise<unknown> };
    const w = window as unknown as { __TAURI_INTERNALS__: Internals };
    const orig = w.__TAURI_INTERNALS__.invoke;
    window.__volumeCalls = [];
    w.__TAURI_INTERNALS__.invoke = (cmd, args, ...rest) => {
      if (cmd === c) window.__volumeCalls.push(args!.volume!);
      return orig.call(w.__TAURI_INTERNALS__, cmd, args, ...rest);
    };
  }, cmd);
const sent = (page: Page) => page.evaluate(() => window.__volumeCalls);

test('a_real_double_click_in_the_middle_resets_to_unity_without_dipping_the_level', async ({ page }) => {
  await open(page);
  const fader = page.getByRole('slider', { name: 'Music volume' });
  await page.evaluate(() => window.__padvibeDemo.midiCc(7, 127));
  await expect.poll(() => now(fader)).toBe(100);
  await record(page, 'update_fader_volume');
  const b = await box(fader);
  await page.mouse.dblclick(b.x + 12, b.y + b.height / 2); // on the track, far from the thumb at the top
  await page.waitForTimeout(900); // longer than the double-click interval and the 30 Hz state echo
  expect(await sent(page)).toEqual([1]);
  expect(await now(fader)).toBe(100);
});

test('grabbing_the_thumb_off_centre_does_not_nudge_the_value', async ({ page }) => {
  await open(page);
  const fader = page.getByRole('slider', { name: 'Music volume' });
  await page.evaluate(() => window.__padvibeDemo.midiCc(7, 64));
  await expect.poll(() => now(fader)).toBe(50);
  await page.waitForTimeout(300); // let the 80 ms ease finish so the thumb box is where it will stay
  await record(page, 'update_fader_volume');
  const t = await box(fader.locator('.thumb'));
  await page.mouse.move(t.x + 12, t.y + 1); // the top edge of the thumb
  await page.mouse.down();
  await page.waitForTimeout(100);
  expect(await now(fader)).toBe(50);
  await page.mouse.up();
  await page.waitForTimeout(600);
  expect(await sent(page)).toEqual([]);
  expect(await now(fader)).toBe(50);
});
