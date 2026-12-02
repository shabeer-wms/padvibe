<script lang="ts" module>
  export type Pt = { t: number; v: number | null };
  export type Series = { name: string; color: string; pts: Pt[]; step?: boolean; area?: boolean };
</script>

<script lang="ts">
  import { formatClock } from '../lib/format';
  import { nearest, WINDOW_MS } from './history';

  /** An SVG time graph of the last 5 minutes ending at `now`; hover shows time and values. */
  let {
    label,
    series,
    min,
    max,
    now,
    fmt,
    ref = null,
    height = 72,
  }: {
    label: string;
    series: Series[];
    min: number;
    max: number;
    now: number;
    fmt: (v: number) => string;
    ref?: { v: number; label: string } | null;
    height?: number;
  } = $props();

  let w = $state(0);
  let hx = $state<number | null>(null);
  const x = (t: number) => ((t - (now - WINDOW_MS)) / WINDOW_MS) * w;
  const y = (v: number) => height - ((Math.min(max, Math.max(min, v)) - min) / (max - min || 1)) * height;

  /** Runs of consecutive points with a value (a null is a gap). */
  function runs(pts: Pt[]) {
    const out: { t: number; v: number }[][] = [];
    let cur: { t: number; v: number }[] = [];
    for (const p of pts) {
      if (p.v == null) {
        if (cur.length) out.push(cur);
        cur = [];
      } else cur.push({ t: p.t, v: p.v });
    }
    if (cur.length) out.push(cur);
    return out;
  }
  function line(s: Series) {
    return runs(s.pts)
      .map((r) =>
        r.map((p, i) => (i === 0 ? `M${x(p.t).toFixed(1)} ${y(p.v).toFixed(1)}` : s.step ? `H${x(p.t).toFixed(1)}V${y(p.v).toFixed(1)}` : `L${x(p.t).toFixed(1)} ${y(p.v).toFixed(1)}`)).join(''),
      )
      .join('');
  }
  function area(s: Series) {
    return runs(s.pts)
      .map((r) => `${r.map((p, i) => `${i ? 'L' : 'M'}${x(p.t).toFixed(1)} ${y(p.v).toFixed(1)}`).join('')}L${x(r.at(-1)!.t).toFixed(1)} ${height}L${x(r[0].t).toFixed(1)} ${height}Z`)
      .join('');
  }

  const hoverT = $derived(hx == null || !w ? null : now - WINDOW_MS + (hx / w) * WINDOW_MS);
  const hits = $derived(hoverT == null ? [] : series.map((s) => ({ s, p: nearest(s.pts, hoverT) })).filter((h) => h.p));
  const current = $derived(series.map((s) => s.pts.filter((p) => p.v != null).at(-1)?.v ?? null));
</script>

<figure class="graph" aria-label={label}>
  <figcaption>
    <span class="cap">{label}</span>
    <span class="now">
      {#each series as s, i (s.name)}
        <span style:color={s.color}>{series.length > 1 ? `${s.name} ` : ''}{current[i] == null ? '—' : fmt(current[i]!)}</span>
      {/each}
    </span>
  </figcaption>
  <div
    class="plot"
    style:height="{height}px"
    bind:clientWidth={w}
    role="img"
    aria-label="{label}, last 5 minutes"
    onpointermove={(e) => (hx = e.clientX - e.currentTarget.getBoundingClientRect().left)}
    onpointerleave={() => (hx = null)}
  >
    {#if w > 0}
      <svg width={w} {height} aria-hidden="true">
        {#each [0.25, 0.5, 0.75] as g (g)}<line class="grid" x1="0" x2={w} y1={g * height} y2={g * height} />{/each}
        {#if ref}
          <line class="ref" x1="0" x2={w} y1={y(ref.v)} y2={y(ref.v)} />
          <text class="reflabel" x={w - 4} y={y(ref.v) - 3} text-anchor="end">{ref.label}</text>
        {/if}
        {#each series as s (s.name)}
          {#if s.area}<path d={area(s)} style:fill={s.color} opacity="0.18" />{/if}
          <path d={line(s)} fill="none" style:stroke={s.color} stroke-width="1.5" stroke-linejoin="round" />
        {/each}
        {#if hits.length}
          <line class="cursor" x1={x(hits[0].p!.t)} x2={x(hits[0].p!.t)} y1="0" y2={height} />
          {#each hits as h (h.s.name)}<circle cx={x(h.p!.t)} cy={y(h.p!.v!)} r="3" style:fill={h.s.color} />{/each}
        {/if}
      </svg>
    {/if}
    {#if hits.length}
      <div class="tip" role="tooltip" style:left="{Math.min(Math.max(0, x(hits[0].p!.t) - 60), Math.max(0, w - 130))}px">
        <b>{formatClock(hits[0].p!.t)}</b>
        {#each hits as h (h.s.name)}<span style:color={h.s.color}>{series.length > 1 ? `${h.s.name} ` : ''}{fmt(h.p!.v!)}</span>{/each}
      </div>
    {/if}
  </div>
</figure>

<style>
  .graph {
    margin: 0;
    min-width: 0;
  }
  figcaption {
    display: flex;
    align-items: baseline;
    gap: 8px;
    margin-bottom: 4px;
  }
  .cap {
    flex: 1;
    font-size: 11px;
    font-weight: 600;
    color: var(--sec);
  }
  .now {
    display: flex;
    gap: 8px;
    font-family: var(--font-mono);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }
  .plot {
    position: relative;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--raised);
    overflow: hidden;
    cursor: crosshair;
  }
  svg {
    display: block;
  }
  .grid {
    stroke: var(--line);
    stroke-width: 1;
  }
  .ref {
    stroke: var(--sec);
    stroke-width: 1;
    stroke-dasharray: 4 3;
  }
  .reflabel {
    fill: var(--sec);
    font-size: 9.5px;
    font-family: var(--font-mono);
  }
  .cursor {
    stroke: var(--sec);
    stroke-width: 1;
  }
  .tip {
    position: absolute;
    top: 4px;
    display: flex;
    gap: 6px;
    padding: 2px 6px;
    border-radius: 4px;
    background: var(--surface);
    border: 1px solid var(--line2);
    font-family: var(--font-mono);
    font-size: 10.5px;
    white-space: nowrap;
    pointer-events: none;
  }
</style>
