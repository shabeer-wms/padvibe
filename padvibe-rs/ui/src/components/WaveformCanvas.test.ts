import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { reactiveProps } from '../test/props.svelte';
import WaveformCanvas from './WaveformCanvas.svelte';

/** Every stroke: the strokeStyle in force and how many bars (moveTo calls) the path held. */
const strokes: { style: string; bars: number }[] = [];
let comp: ReturnType<typeof mount> | undefined;

beforeEach(() => {
  strokes.length = 0;
  globalThis.Path2D = class {
    bars = 0;
    moveTo() {
      this.bars++;
    }
    lineTo() {}
  } as never;
  HTMLCanvasElement.prototype.getContext = (() => {
    const ctx = {
      strokeStyle: '' as string,
      lineWidth: 0,
      lineCap: '',
      setTransform() {},
      stroke: (p: { bars: number }) => strokes.push({ style: ctx.strokeStyle, bars: p.bars }),
    };
    return ctx;
  }) as never;
});
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
});

function mountIn(wrap: HTMLElement, props: { peaks: number[] | null; progress: number; tone?: string }) {
  document.body.append(wrap);
  Object.defineProperty(HTMLElement.prototype, 'clientWidth', { configurable: true, get: () => 100 });
  Object.defineProperty(HTMLElement.prototype, 'clientHeight', { configurable: true, get: () => 152 });
  comp = mount(WaveformCanvas, { target: wrap, props });
  flushSync();
}
const wrapWith = (vars: string) => Object.assign(document.createElement('div'), { style: vars });

describe('WaveformCanvas', () => {
  it('uses the tile colours for the rest and played bars', () => {
    mountIn(wrapWith('--wave-rest: #111; --wave-played: #222'), { peaks: [0.5], progress: 0.5, tone: 'stopped/1' });
    expect(strokes.map((s) => s.style)).toEqual(['#111', '#222']);
  });

  it('redraws_when_the_tone_changes_even_if_the_played_bar_count_does_not', () => {
    const wrap = wrapWith('--wave-rest: #111; --wave-played: #222');
    const props = reactiveProps({ peaks: [0.5] as number[] | null, progress: 0, tone: 'stopped/1' });
    mountIn(wrap, props);
    const first = strokes.length;
    expect(first).toBeGreaterThan(0);

    // what a pad starting to play does: new colours on the tile, same progress
    wrap.style.cssText = '--wave-rest: #333; --wave-played: #444';
    props.tone = 'playing/1';
    flushSync();
    expect(strokes.length).toBeGreaterThan(first);
    expect(strokes.slice(first).map((s) => s.style)).toEqual(['#333', '#444']);

    // a hue change in Pad settings is a tone change too
    const second = strokes.length;
    wrap.style.cssText = '--wave-rest: #555; --wave-played: #666';
    props.tone = 'playing/7';
    flushSync();
    expect(strokes.slice(second).map((s) => s.style)).toEqual(['#555', '#666']);
  });
});
