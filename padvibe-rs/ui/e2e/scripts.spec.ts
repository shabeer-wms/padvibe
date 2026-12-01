import { expect, test, type Locator, type Page, type TestInfo } from '@playwright/test';
import {
  ARABIC, DEVANAGARI, EMOJI, FADER_NAMES, LATIN, LONG_ARABIC, LONG_MIXED, MALAYALAM, PAD_NAMES,
  scriptsFixture, TAB_NAMES,
} from './fixtures/names';

const BUNDLED = ['Noto Sans Malayalam', 'Noto Sans Devanagari', 'Noto Sans Arabic'];
const LONG = new Set([LONG_MIXED, LONG_ARABIC]);

declare global {
  interface Window {
    __padvibeDemo: { setState(s: unknown): Promise<void> };
    __draws: number;
  }
}

async function open(page: Page, size = { width: 1280, height: 720 }) {
  await page.setViewportSize(size);
  await page.goto('/');
  await page.waitForFunction(() => !!window.__padvibeDemo);
  await page.evaluate((s) => window.__padvibeDemo.setState(s), scriptsFixture as never);
  await expect(page.locator('[data-pad="1"] .name')).toHaveText(MALAYALAM[0]);
  // Same-origin woff2 files, bundled with the app: they must load, or the glyphs below would be
  // tofu boxes (or a system font that a Linux install may not have) and the geometry meaningless.
  await page.waitForFunction(
    (families) => families.every((f) =>
      [...document.fonts].some((x) => x.family.replace(/["']/g, '') === f && x.status === 'loaded')),
    BUNDLED,
  );
  await page.evaluate(() => document.fonts.ready);
  // Still frames: no hover pulses or slide transitions while measuring.
  await page.addStyleTag({ content: '*{animation:none!important;transition:none!important}' });
}

/**
 * Glyph ink that would be clipped. The element is un-clipped, then the page is captured in a band
 * `margin` px above and below its box; ink in either band lies outside the box, where the real
 * `overflow: hidden` (or scroll container) cuts it off. `hide` blanks neighbouring elements.
 */
async function inkOutsideBox(page: Page, el: Locator, info: TestInfo, label: string, margin = 4) {
  await el.scrollIntoViewIfNeeded();
  const restore = await el.evaluate((n) => {
    const s = (n as HTMLElement).style;
    const old = [s.overflow, s.textOverflow];
    s.overflow = 'visible';
    s.textOverflow = 'clip';
    return old;
  });
  const b = (await el.boundingBox())!;
  const x = Math.floor(b.x);
  const y = Math.floor(b.y) - margin;
  const w = Math.ceil(b.x + b.width) - x;
  const h = Math.ceil(b.y + b.height) + margin - y;
  const png = await page.screenshot({ clip: { x, y, width: w, height: h } });
  await info.attach(`${label}.png`, { body: png, contentType: 'image/png' });
  await el.evaluate((n, [o, t]) => {
    (n as HTMLElement).style.overflow = o;
    (n as HTMLElement).style.textOverflow = t;
  }, restore);
  return page.evaluate(
    async ({ b64, top, bottom }) => {
      const img = await createImageBitmap(await (await fetch(`data:image/png;base64,${b64}`)).blob());
      const c = document.createElement('canvas');
      c.width = img.width;
      c.height = img.height;
      const g = c.getContext('2d')!;
      g.drawImage(img, 0, 0);
      const d = g.getImageData(0, 0, c.width, c.height).data;
      const seen = new Map<number, number>();
      for (let i = 0; i < d.length; i += 4) {
        const k = (d[i] << 16) | (d[i + 1] << 8) | d[i + 2];
        seen.set(k, (seen.get(k) ?? 0) + 1);
      }
      const bg = [...seen].sort((a, z) => z[1] - a[1])[0][0];
      const [br, bgn, bb] = [bg >> 16, (bg >> 8) & 255, bg & 255];
      const scale = img.height / (top + bottom + 1e-9 + 0) || 1;
      void scale;
      const dpr = img.width / Math.round(img.width / (window.devicePixelRatio || 1)) || 1;
      void dpr;
      let above = 0, below = 0, inside = 0;
      for (let yy = 0; yy < c.height; yy++) {
        for (let xx = 0; xx < c.width; xx++) {
          const i = (yy * c.width + xx) * 4;
          const diff = Math.abs(d[i] - br) + Math.abs(d[i + 1] - bgn) + Math.abs(d[i + 2] - bb);
          if (diff < 60) continue;
          const cy = (yy + 0.5) / window.devicePixelRatio; // CSS px from the clip's top
          if (cy < top - 0.5) above++;
          else if (cy > bottom + 0.5) below++;
          else inside++;
        }
      }
      return { above, below, inside };
    },
    { b64: png.toString('base64'), top: margin + (b.y - Math.floor(b.y)), bottom: margin + (b.y - Math.floor(b.y)) + b.height },
  );
}

async function expectNoClipping(page: Page, el: Locator, info: TestInfo, label: string, margin?: number) {
  const r = await inkOutsideBox(page, el, info, label, margin);
  expect(r.inside, `${label}: nothing drawn`).toBeGreaterThan(0);
  expect(r, `${label}: ink outside the box would be clipped`).toMatchObject({ above: 0, below: 0 });
}

/** Text geometry of an element: its box, the ink-free text range, truncation and direction. */
const metrics = (el: Locator) =>
  el.evaluate((n) => {
    const e = n as HTMLElement;
    const r = document.createRange();
    r.selectNodeContents(e);
    const t = r.getBoundingClientRect();
    const b = e.getBoundingClientRect();
    const cs = getComputedStyle(e);
    return {
      box: { l: b.left, r: b.right, t: b.top, b: b.bottom },
      text: { l: t.left, r: t.right, t: t.top, b: t.bottom },
      truncated: e.scrollWidth > e.clientWidth,
      overflow: cs.overflowX, textOverflow: cs.textOverflow, direction: cs.direction,
      family: cs.fontFamily, dirAttr: e.getAttribute('dir'),
    };
  });

test.beforeEach(async ({ page }) => {
  // Waveform canvases sit behind the names; hiding them leaves the ink analysis a flat background.
  await page.addInitScript(() => {
    document.addEventListener('DOMContentLoaded', () => {
      const s = document.createElement('style');
      s.textContent = '.tile canvas{visibility:hidden}';
      document.head.append(s);
    });
  });
});

test('pad_names_do_not_clip_joined_glyphs', async ({ page }, info) => {
  await open(page);
  for (const [i, name] of PAD_NAMES.entries()) {
    const tile = page.locator(`[data-pad="${i}"]`);
    const el = tile.locator('.name');
    await expect(el).toHaveText(name);
    const m = await metrics(el);
    const t = (await tile.evaluate((n) => {
      const b = n.getBoundingClientRect();
      return { l: b.left, r: b.right, t: b.top, b: b.bottom, over: n.scrollWidth > n.clientWidth };
    }));
    const key = (await tile.locator('.key').boundingBox())!;

    // Rendered text box within the name box (line-height leaves room for tall stacks), 0.5 px slack.
    expect(m.text.t, `${name}: text top`).toBeGreaterThanOrEqual(m.box.t - 0.5);
    expect(m.text.b, `${name}: text bottom`).toBeLessThanOrEqual(m.box.b + 0.5);
    // Truncation is by ellipsis, only for names that do not fit, and never spills out of the tile.
    expect(m.overflow).toBe('hidden');
    expect(m.textOverflow).toBe('ellipsis');
    expect(m.truncated, `${name}: truncated`).toBe(LONG.has(name));
    expect(m.box.l).toBeGreaterThanOrEqual(t.l);
    expect(m.box.r).toBeLessThanOrEqual(t.r);
    expect(m.box.r).toBeLessThanOrEqual(key.x + 0.5);
    expect(t.over, `${name}: tile overflow`).toBe(false);
    for (const f of BUNDLED) expect(m.family).toContain(f);

    await expectNoClipping(page, el, info, `pad-${i}`);
  }
});

test('arabic_names_align_rtl_via_dir_auto', async ({ page }) => {
  await open(page);
  const check = async (el: Locator, rtl: boolean, label: string) => {
    const m = await metrics(el);
    expect(m.dirAttr, label).toBe('auto');
    expect(m.direction, label).toBe(rtl ? 'rtl' : 'ltr');
    if (!m.truncated) {
      // A short name sits against the start edge: right for Arabic, left for everything else.
      const gap = rtl ? m.box.r - m.text.r : m.text.l - m.box.l;
      const far = rtl ? m.text.l - m.box.l : m.box.r - m.text.r;
      expect(Math.abs(gap), `${label}: start edge`).toBeLessThanOrEqual(1);
      expect(far, `${label}: free space on the end side`).toBeGreaterThan(1);
    }
  };
  for (const [i, name] of PAD_NAMES.entries()) {
    const rtl = [...ARABIC, LONG_ARABIC].includes(name);
    await check(page.locator(`[data-pad="${i}"] .name`), rtl, `pad ${name}`);
  }
  // Same attribute on the other name carriers.
  const tabs = page.getByRole('tab');
  for (const [i, name] of TAB_NAMES.entries()) {
    const m = await metrics(tabs.nth(i));
    expect(m.dirAttr).toBe('auto');
    expect(m.direction, `tab ${name}`).toBe(ARABIC.includes(name) || name === ARABIC[0] ? 'rtl' : 'ltr');
  }
  const names = page.locator('aside .strip:not(.master) .name');
  for (const [i, name] of FADER_NAMES.entries()) {
    const m = await metrics(names.nth(i));
    expect(m.dirAttr).toBe('auto');
    expect(m.direction, `fader ${name}`).toBe(name === ARABIC[0] ? 'rtl' : 'ltr');
  }
});

test('tab_chips_and_fader_names_render_all_scripts', async ({ page }, info) => {
  await open(page);

  const tabs = page.getByRole('tab');
  await expect(tabs).toHaveText(TAB_NAMES);
  for (const [i, name] of TAB_NAMES.entries()) {
    const chip = tabs.nth(i);
    const m = await metrics(chip);
    expect(m.text.t, `${name}: tab text top`).toBeGreaterThanOrEqual(m.box.t - 0.5);
    expect(m.text.b, `${name}: tab text bottom`).toBeLessThanOrEqual(m.box.b + 0.5);
    expect(m.truncated, `${name}: chip clips its text`).toBe(false);
    for (const f of BUNDLED) expect(m.family).toContain(f);
  }
  // The scroll container around the chips is what would cut a tall glyph.
  const strip = page.locator('.tabs');
  const stripInk = await Promise.all(
    TAB_NAMES.map(async (name, i) => {
      await tabs.nth(i).scrollIntoViewIfNeeded();
      return { name, ...(await inkOutsideBox(page, strip, info, `tabs-around-${i}`, 5)) };
    }),
  );
  for (const r of stripInk) expect(r, `tab strip with ${r.name}`).toMatchObject({ above: 0, below: 0 });

  const faders = page.locator('aside .strip:not(.master) .name');
  await expect(faders).toHaveText(FADER_NAMES);
  for (const [i, name] of FADER_NAMES.entries()) {
    const el = faders.nth(i);
    const m = await metrics(el);
    expect(m.text.t, `${name}: fader text top`).toBeGreaterThanOrEqual(m.box.t - 0.5);
    expect(m.text.b, `${name}: fader text bottom`).toBeLessThanOrEqual(m.box.b + 0.5);
    expect(m.overflow).toBe('hidden');
    expect(m.textOverflow).toBe('ellipsis');
    // Strips are 52-62 px wide, so even a short Malayalam word may need the ellipsis; the long one must.
    if (name === LONG_MIXED) expect(m.truncated, `${name}: fader truncated`).toBe(true);
    for (const f of BUNDLED) expect(m.family).toContain(f);
    await expectNoClipping(page, el, info, `fader-${i}`);
  }
});

test('pad_settings_dialog_shows_names_and_file_names', async ({ page }, info) => {
  await open(page);
  for (const i of [1, 4, 5, 7]) {
    await page.locator(`[data-pad="${i}"]`).click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Pad settings' }).click();
    const title = page.locator('.d-title');
    const file = page.locator('.d-sub .d-mono');
    await expect(title).toHaveText(PAD_NAMES[i]);
    await expect(file).toHaveText(`${PAD_NAMES[i]}.wav`);
    // The mono face has no Malayalam, Devanagari or Arabic: its stack must fall back to the bundled fonts.
    for (const el of [title, file]) for (const f of BUNDLED) expect((await metrics(el)).family).toContain(f);
    await page.locator('.d-sub').evaluate((n) => ((n as HTMLElement).style.visibility = 'hidden'));
    await expectNoClipping(page, title, info, `dialog-title-${i}`);
    await page.locator('.d-sub').evaluate((n) => ((n as HTMLElement).style.visibility = ''));
    await page.locator('.d-title').evaluate((n) => ((n as HTMLElement).style.visibility = 'hidden'));
    await expectNoClipping(page, page.locator('.d-sub'), info, `dialog-file-${i}`);
    await page.keyboard.press('Escape');
    await expect(title).toBeHidden();
  }
});

test('layout_at_1280_and_800_and_600_widths', async ({ page }) => {
  await open(page);
  const labels = page.locator('header .label').first();
  const toggle = page.getByRole('button', { name: 'Toggle mixer' });
  const mixer = page.getByRole('complementary', { name: 'Mixer' });
  const noPageScroll = () => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth);
  const tileBoxes = () => page.locator('.tile').evaluateAll((ts) => ts.map((t) => {
    const b = t.getBoundingClientRect();
    return { l: b.left, r: b.right, w: b.width };
  }));

  // 1280: full chips, mixer docked on the right at 320 px.
  await expect(labels).toBeVisible();
  await expect(page.locator('header .app-name')).toBeVisible();
  await expect(toggle).toBeHidden();
  await expect(mixer).toBeVisible();
  expect((await mixer.boundingBox())!.width).toBe(320);
  expect((await mixer.boundingBox())!.x + 320).toBe(1280);
  expect(await noPageScroll()).toBe(true);
  const cols1280 = new Set((await tileBoxes()).filter((t) => t.w > 0).map((t) => Math.round(t.l)));
  expect(cols1280.size).toBeGreaterThanOrEqual(4);

  for (const [width, height] of [[800, 600], [600, 420]]) {
    await page.setViewportSize({ width, height });
    // Chips collapse to 30 px icon buttons; the mixer becomes a drawer opened from the toggle.
    await expect(labels).toBeHidden();
    await expect(page.locator('header .app-name')).toBeHidden();
    for (const b of await page.locator('header .chip').all()) {
      expect((await b.boundingBox())!.width, `${width}: chip width`).toBe(30);
    }
    await expect(toggle).toBeVisible();
    await expect(mixer).toBeHidden();
    expect(await noPageScroll(), `${width}: no horizontal page scroll`).toBe(true);
    const tiles = await tileBoxes();
    expect(Math.max(...tiles.map((t) => t.r)), `${width}: tiles inside the window`).toBeLessThanOrEqual(width);
    expect(new Set(tiles.map((t) => Math.round(t.l))).size, `${width}: at least 2 columns`).toBeGreaterThanOrEqual(2);

    await toggle.click();
    await expect(mixer).toBeVisible();
    const box = (await mixer.boundingBox())!;
    expect(box.x + box.width, `${width}: drawer flush right`).toBe(width);
    expect(box.width).toBe(320);
    expect(box.y + box.height).toBeLessThanOrEqual(height);
    await page.keyboard.press('Escape');
    await expect(mixer).toBeHidden();
  }

  await page.setViewportSize({ width: 1280, height: 720 });
  await expect(labels).toBeVisible();
  await expect(mixer).toBeVisible();
});

test('meter_canvas_repaints_only_on_change', async ({ page }) => {
  test.setTimeout(90_000);
  await open(page);
  const spy = () => page.evaluate(() => {
    window.__draws = 0;
    const P = CanvasRenderingContext2D.prototype as unknown as Record<string, (...a: unknown[]) => unknown>;
    for (const m of ['fillRect', 'strokeRect', 'clearRect', 'fill', 'stroke', 'fillText', 'strokeText', 'drawImage']) {
      const orig = P[m];
      P[m] = function (this: unknown, ...a: unknown[]) {
        window.__draws++;
        return orig.apply(this, a);
      };
    }
  });
  const draws = () => page.evaluate(() => window.__draws);
  await spy();
  expect(await page.locator('aside canvas').count()).toBeGreaterThan(1);

  // The demo starts with audio playing, so the meters first fall and their hold lines decay.
  // Wait until nothing paints any more, then watch constant (silent) levels: the demo still
  // emits a level event every 33 ms and a transport event every 100 ms, none may repaint.
  const settle = async () => {
    let prev = -1;
    await expect.poll(async () => {
      const n = await draws();
      const same = n === prev;
      prev = n;
      return same;
    }, { intervals: [1000], timeout: 20000 }).toBe(true);
  };
  await settle();
  await page.evaluate(() => (window.__draws = 0));
  await page.waitForTimeout(2000);
  expect(await draws(), 'repaints with constant levels').toBe(0);

  // The spy is live: audio on the master bus moves the meters and the playing pad's waveform.
  await page.keyboard.press('w'); // pad 1's shortcut; a click would be intercepted by the hover controls
  await expect.poll(draws, { timeout: 3000 }).toBeGreaterThan(10);

  // Pause: levels fall to zero, the meters drop, then everything is still again.
  await page.keyboard.press('w');
  await settle();
  await page.evaluate(() => (window.__draws = 0));
  await page.waitForTimeout(2000);
  expect(await draws(), 'repaints after the meters settled').toBe(0);
});

test('bundled_fonts_draw_the_scripts', async ({ page, browserName }) => {
  test.skip(browserName !== 'chromium', 'asks the Chrome DevTools protocol which font drew the glyphs');
  await open(page);
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('DOM.enable');
  await cdp.send('CSS.enable');
  const { root } = await cdp.send('DOM.getDocument', { depth: -1 });
  const fontsOf = async (selector: string) => {
    const { nodeId } = await cdp.send('DOM.querySelector', { nodeId: root.nodeId, selector });
    return (await cdp.send('CSS.getPlatformFontsForNode', { nodeId })).fonts;
  };
  // Not a system font that happens to be installed here: the shipped files, as on a bare Linux.
  for (const [pad, family] of [[1, 'Noto Sans Malayalam'], [3, 'Noto Sans Devanagari'], [5, 'Noto Sans Arabic']] as const) {
    const fonts = await fontsOf(`[data-pad="${pad}"] .name`);
    expect(fonts.find((f) => f.familyName.startsWith(family) && f.isCustomFont), `pad ${pad}`).toBeTruthy();
  }
});
