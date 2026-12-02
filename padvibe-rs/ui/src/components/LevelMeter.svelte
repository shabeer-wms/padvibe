<script lang="ts">
  import { holdMarkerVisible, MeterBallistics } from '../lib/ballistics';
  import { cssVar, fitCanvas, themeEpoch } from '../lib/canvas';
  import type { Readable } from 'svelte/store';
  import { levels } from '../lib/stores';

  let {
    channel = 'max',
    scale = 1,
    height = 200,
    width = 6,
    segmented = false,
    feed = levels,
  }: {
    channel?: 'l' | 'r' | 'max';
    scale?: number;
    height?: number;
    width?: number;
    /** LED-style: 3 px segments with 1 px gaps (the master's stereo meter). */
    segmented?: boolean;
    /** Where the peaks come from; the master bus by default. */
    feed?: Readable<{ peakL: number; peakR: number } | null>;
  } = $props();

  let canvas: HTMLCanvasElement;
  const ballistics = new MeterBallistics();
  let pending = 0;
  let raf = 0;
  let drawn = '';
  let last = { value: 0, hold: 0 };

  function draw(force = false) {
    const mask = Math.round((1 - last.value) * height);
    const hold = holdMarkerVisible(last.hold) ? Math.round((1 - last.hold) * height) : -1;
    const key = `${mask}/${hold}`;
    if (!force && key === drawn) return;
    drawn = key;
    const ctx = fitCanvas(canvas, width, height);
    if (!ctx) return;
    const g = ctx.createLinearGradient(0, height, 0, 0);
    g.addColorStop(0, '#2fbf71');
    g.addColorStop(0.62, '#2fbf71');
    g.addColorStop(0.82, '#f2b93b');
    g.addColorStop(1, '#e5484d');
    ctx.fillStyle = g;
    ctx.fillRect(0, 0, width, height);
    ctx.fillStyle = cssVar(canvas, '--meter-off');
    ctx.fillRect(0, 0, width, mask);
    if (segmented) {
      // the gaps are cut out of whatever was drawn, so lit and unlit segments both show
      ctx.globalCompositeOperation = 'destination-out';
      for (let y = height - 4; y > 0; y -= 4) ctx.fillRect(0, y, width, 1);
      ctx.globalCompositeOperation = 'source-over';
    }
    if (hold >= 0) {
      ctx.fillStyle = cssVar(canvas, '--text');
      ctx.fillRect(0, Math.min(hold, height - 2), width, 2);
    }
  }

  // One ballistics step per frame; the loop stops when the bar and hold marker are fully down.
  function tick() {
    raf = 0;
    last = ballistics.update(pending);
    pending = 0;
    draw();
    if (last.value > 0 || last.hold > 0) raf = requestAnimationFrame(tick);
  }

  $effect(() => {
    const unsub = feed.subscribe((l) => {
      if (!l) return;
      const peak = channel === 'l' ? l.peakL : channel === 'r' ? l.peakR : Math.max(l.peakL, l.peakR);
      pending = Math.max(pending, peak * scale);
      if (!raf) raf = requestAnimationFrame(tick);
    });
    return () => {
      unsub();
      cancelAnimationFrame(raf);
      raf = 0;
    };
  });

  $effect(() => {
    $themeEpoch;
    draw(true);
  });
</script>

<canvas data-channel={channel} class:segmented bind:this={canvas} style:width="{width}px" style:height="{height}px" aria-hidden="true"></canvas>

<style>
  canvas {
    display: block;
    border-radius: 3px;
  }
</style>
