<script lang="ts">
  import { cssVar, fitCanvas, themeEpoch } from '../lib/canvas';
  import type { StereoLevel } from '../lib/types';
  import { CLIP_LIN, DbBallistics, DB_FLOOR, dbFrac, fmtDb, zone } from './meter';

  /** A horizontal stereo meter in dB (-60..0): segmented, a 1.5 s peak-hold line, the peak in
   *  numbers and a CLIP light that stays on until clicked. `level` is linear 0..1. */
  let { level, label, compact = false }: { level: StereoLevel | undefined; label: string; compact?: boolean } = $props();

  const TICKS = $derived(compact ? [-60, -36, -18, 0] : [-60, -48, -36, -24, -18, -12, -6, -3, 0]);
  const BAR = $derived(compact ? 6 : 14);
  const GAP = 3;
  const COLORS = { ok: '#2fbf71', hot: '#f2b93b', over: '#e5484d' };

  let canvas: HTMLCanvasElement;
  let w = $state(0);
  let clip = $state(false);
  let peak = $state(DB_FLOOR);
  const meters = [new DbBallistics(), new DbBallistics()];
  const pending = [0, 0];
  let raf = 0;

  function draw() {
    const h = 2 * BAR + GAP;
    const ctx = w > 0 && canvas ? fitCanvas(canvas, w, h) : null;
    if (!ctx) return;
    const off = cssVar(canvas, '--meter-off');
    const n = Math.max(1, Math.floor(w / 4)); // 3 px segments, 1 px gaps
    const sw = w / n;
    meters.forEach((m, row) => {
      const y = row * (BAR + GAP);
      const lit = dbFrac(m.db) * n;
      for (let i = 0; i < n; i++) {
        ctx.fillStyle = i < lit ? COLORS[zone(DB_FLOOR + ((i + 0.5) / n) * -DB_FLOOR)] : off;
        ctx.fillRect(i * sw, y, sw - 1, BAR);
      }
      if (m.hold > DB_FLOOR) {
        ctx.fillStyle = cssVar(canvas, '--text');
        ctx.fillRect(Math.min(w - 2, dbFrac(m.hold) * w - 1), y, 2, BAR);
      }
    });
  }

  function tick() {
    raf = 0;
    const now = performance.now();
    meters.forEach((m, i) => m.update(pending[i], now));
    pending[0] = pending[1] = 0;
    const p = Math.round(Math.max(meters[0].hold, meters[1].hold) * 10) / 10;
    if (p !== peak) peak = p;
    draw();
    if (!meters.every((m) => m.idle)) raf = requestAnimationFrame(tick);
  }

  $effect(() => {
    if (!level) return;
    pending[0] = Math.max(pending[0], level.l);
    pending[1] = Math.max(pending[1], level.r);
    if (level.l >= CLIP_LIN || level.r >= CLIP_LIN) clip = true;
    if (!raf) raf = requestAnimationFrame(tick);
  });
  $effect(() => () => cancelAnimationFrame(raf));
  $effect(() => {
    $themeEpoch;
    void w;
    draw();
  });
</script>

<div class="meter" class:compact data-meter={label}>
  {#if !compact}
    <div class="lr" aria-hidden="true"><span>L</span><span>R</span></div>
  {/if}
  <div
    class="bars"
    bind:clientWidth={w}
    role="meter"
    aria-label="{label} level"
    aria-valuemin={DB_FLOOR}
    aria-valuemax={0}
    aria-valuenow={peak}
    aria-valuetext="{fmtDb(peak)} dB"
  >
    <canvas bind:this={canvas} style:height="{2 * BAR + GAP}px" aria-hidden="true"></canvas>
    <div class="scale" aria-hidden="true">
      {#each TICKS as t (t)}<span style:left="{dbFrac(t) * 100}%">{t}</span>{/each}
    </div>
  </div>
  <div class="read">
    <span class="peak" class:over={peak > -6} data-testid="peak-db">{fmtDb(peak)}</span>
    <button
      class="clip"
      class:on={clip}
      aria-pressed={clip}
      aria-label="{label} clip"
      title={clip ? 'Clipped: click to reset' : 'No clipping'}
      onclick={() => (clip = false)}>CLIP</button
    >
  </div>
</div>

<style>
  .meter {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    align-items: start;
    gap: 8px;
    min-width: 0;
  }
  .meter.compact {
    grid-template-columns: minmax(0, 1fr);
    gap: 3px;
  }
  .compact .read {
    order: -1;
    flex-direction: row;
    justify-content: space-between;
  }
  .lr {
    display: flex;
    flex-direction: column;
    gap: 3px;
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 600;
    line-height: 14px;
    color: var(--sec);
  }
  .bars {
    min-width: 0;
  }
  canvas {
    display: block;
    width: 100%;
  }
  .scale {
    position: relative;
    height: 13px;
    margin-top: 2px;
    font-family: var(--font-mono);
    font-size: 9.5px;
    color: var(--ter);
  }
  .compact .scale {
    height: 11px;
    font-size: 8.5px;
  }
  .scale span {
    position: absolute;
    transform: translateX(-50%);
  }
  .scale span:first-child {
    transform: none;
  }
  .scale span:last-child {
    transform: translateX(-100%);
  }
  .read {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 4px;
  }
  .peak {
    min-width: 40px;
    text-align: right;
    font-family: var(--font-mono);
    font-size: 13px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .compact .peak {
    font-size: 11px;
    min-width: 0;
  }
  .peak.over {
    color: var(--amber);
  }
  .clip {
    height: 18px;
    padding: 0 6px;
    border: 1px solid var(--line2);
    border-radius: 4px;
    background: transparent;
    color: var(--ter);
    font-family: var(--font-mono);
    font-size: 9.5px;
    font-weight: 700;
    letter-spacing: 0.5px;
    cursor: pointer;
  }
  .clip.on {
    border-color: var(--red);
    background: var(--red);
    color: var(--on-solid);
  }
  .clip:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
