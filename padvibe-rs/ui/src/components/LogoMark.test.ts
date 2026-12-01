import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it } from 'vitest';
import { mockTauri } from '../test/mockTauri';
import indexHtml from '../../index.html?raw';
import markSvg from '../../public/logo-mark.svg?raw';
import LogoMark from './LogoMark.svelte';
import Splash from './Splash.svelte';
import TopBar from './TopBar.svelte';

let comp: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
});

function mountIt(c: typeof LogoMark | typeof Splash | typeof TopBar, props: Record<string, unknown> = {}) {
  mockTauri();
  comp = mount(c as typeof LogoMark, { target: document.body, props });
  flushSync();
}

function expectMark(root: ParentNode) {
  const svg = root.querySelector('svg[viewBox="0 0 732 500"]')!;
  expect(svg).not.toBeNull();
  expect(svg.querySelectorAll('rect')).toHaveLength(9);
  expect(svg.getAttribute('aria-hidden')).toBe('true');
  return svg;
}

describe('PadVibe logo', () => {
  it('logo_mark_sizes_by_height_and_keeps_the_ratio', () => {
    mountIt(LogoMark, { size: 20 });
    const svg = expectMark(document.body);
    expect(svg.getAttribute('height')).toBe('20');
    expect(Number(svg.getAttribute('width'))).toBeCloseTo((20 * 732) / 500);
  });

  it('logo_mark_with_a_title_is_an_image_not_hidden', () => {
    mountIt(LogoMark, { size: 20, title: 'PadVibe' });
    const svg = document.querySelector('svg')!;
    expect(svg.getAttribute('role')).toBe('img');
    expect(svg.getAttribute('aria-label')).toBe('PadVibe');
    expect(svg.hasAttribute('aria-hidden')).toBe(false);
  });

  it('top_bar_shows_the_logo_next_to_the_wordmark', () => {
    mountIt(TopBar, { ontogglemixer() {} });
    const brand = document.querySelector('header .brand')!;
    expectMark(brand);
    expect(brand.querySelector('.app-name')!.textContent).toBe('PadVibe');
    expect(brand.querySelector('rect[rx]')).toBeNull();
  });

  it('splash_shows_the_logo', () => {
    mountIt(Splash);
    expectMark(document.querySelector('.splash')!);
  });

  it('index_html_links_the_svg_favicon_and_the_title', () => {
    const html = indexHtml;
    expect(html).toContain('<link rel="icon" type="image/svg+xml" href="/logo-mark.svg" />');
    expect(html).toContain('<title>PadVibe</title>');
    expect(markSvg).toContain('#29397a');
  });
});
