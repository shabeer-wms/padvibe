<script lang="ts">
  import { cssVar, fitCanvas, themeEpoch } from '../lib/canvas';

  /**
   * Bars every 4 px from the left; colors come from --wave-rest / --wave-played on an ancestor.
   * Those are read at draw time, so `tone` must change whenever they would (pad state, hue).
   */
  let { peaks, progress, tone = '' }: { peaks: number[] | null; progress: number; tone?: string } = $props();

  const STEP = 4;
  const CENTER = 64; // clear of the name row above and the transport row below
  let canvas: HTMLCanvasElement;
  let w = $state(0);
  let h = $state(0);

  const bars = $derived(w > 0 ? Math.floor((w - 8) / STEP) + 1 : 0);
  // Only the integer bar count matters, so the canvas redraws once per bar, not per tick.
  const playedBars = $derived(Math.min(bars, Math.floor(progress * bars)));

  function draw(n: number, played: number, data: number[] | null) {
    const ctx = fitCanvas(canvas, w, h);
    if (!ctx || n === 0) return;
    const rest = new Path2D();
    const done = new Path2D();
    for (let k = 0; k < n; k++) {
      const lo = data && data.length ? Math.floor((k * data.length) / n) : 0;
      const hi = data && data.length ? Math.max(lo + 1, Math.floor(((k + 1) * data.length) / n)) : 0;
      let peak = 0;
      for (let j = lo; j < hi; j++) peak = Math.max(peak, data![j]);
      const amp = 3 + 22 * Math.min(1, peak);
      const x = 4 + k * STEP;
      (k < played ? done : rest).moveTo(x, CENTER - amp);
      (k < played ? done : rest).lineTo(x, CENTER + amp);
    }
    ctx.lineWidth = 2.2;
    ctx.lineCap = 'round';
    ctx.strokeStyle = cssVar(canvas, '--wave-rest');
    ctx.stroke(rest);
    ctx.strokeStyle = cssVar(canvas, '--wave-played');
    ctx.stroke(done);
  }

  $effect(() => {
    $themeEpoch;
    tone;
    draw(bars, playedBars, peaks);
  });
</script>

<canvas bind:this={canvas} bind:clientWidth={w} bind:clientHeight={h} aria-hidden="true"></canvas>

<style>
  canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }
</style>
