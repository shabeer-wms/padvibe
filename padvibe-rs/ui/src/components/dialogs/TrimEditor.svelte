<script lang="ts">
  /**
   * The pad's trim region over its waveform: two draggable markers (start, end) and the same values
   * as numeric fields. Times are absolute file seconds; `end` null means the end of the file.
   * `onchange` fires once per committed edit (marker release, field change), never while dragging.
   */
  let {
    peaks,
    length,
    start,
    end,
    color,
    onchange,
  }: {
    peaks: number[] | null;
    /** The file length as far as the UI knows it (seconds). */
    length: number;
    start: number;
    end: number | null;
    color: string;
    onchange: (start: number, end: number | null) => void;
  } = $props();

  const W = 480;
  const H = 72;
  const MIN_REGION = 0.06; // the core wants the region longer than 50 ms
  let box: SVGSVGElement;
  let drag = $state<{ which: 'start' | 'end'; t: number } | null>(null);

  const len = $derived(Math.max(length, end ?? 0, start + MIN_REGION, 0.1));
  const s = $derived(drag?.which === 'start' ? drag.t : start);
  const e = $derived(drag?.which === 'end' ? drag.t : (end ?? len));
  const x = (t: number) => (t / len) * W;

  const bars = $derived.by(() => {
    const n = 120;
    let d = '';
    for (let k = 0; k < n; k++) {
      const v = peaks?.length ? peaks[Math.floor((k * peaks.length) / n)] : 0.15;
      const amp = 2 + (H / 2 - 6) * Math.min(1, v);
      const px = ((k + 0.5) * W) / n;
      d += `M${px.toFixed(1)} ${(H / 2 - amp).toFixed(1)}V${(H / 2 + amp).toFixed(1)}`;
    }
    return d;
  });

  const round = (t: number) => Math.round(t * 1000) / 1000;
  const timeAt = (clientX: number) => {
    const r = box.getBoundingClientRect();
    return r.width > 0 ? Math.min(1, Math.max(0, (clientX - r.left) / r.width)) * len : 0;
  };
  const clampFor = (which: 'start' | 'end', t: number) =>
    which === 'start' ? Math.min(Math.max(0, t), e - MIN_REGION) : Math.max(Math.min(len, t), s + MIN_REGION);

  function down(ev: PointerEvent) {
    if (ev.button !== 0) return;
    const t = timeAt(ev.clientX);
    const which = Math.abs(t - s) <= Math.abs(t - e) ? 'start' : 'end';
    (ev.currentTarget as Element).setPointerCapture?.(ev.pointerId);
    drag = { which, t: clampFor(which, t) };
  }
  function move(ev: PointerEvent) {
    if (drag) drag = { which: drag.which, t: clampFor(drag.which, timeAt(ev.clientX)) };
  }
  function up() {
    if (!drag) return;
    const d = drag;
    drag = null;
    if (d.which === 'start') onchange(round(d.t), end);
    // the end dragged all the way right means "to the end of the file"
    else onchange(start, d.t >= len - 0.001 && length > 0 ? null : round(d.t));
  }
  function field(which: 'start' | 'end', raw: string) {
    if (which === 'end' && raw.trim() === '') return onchange(start, null);
    const v = Number(raw);
    if (!Number.isFinite(v)) return;
    if (which === 'start') onchange(round(Math.max(0, v)), end);
    else onchange(start, round(v));
  }
</script>

<div class="trim">
  <svg
    bind:this={box}
    viewBox="0 0 {W} {H}"
    preserveAspectRatio="none"
    role="group"
    aria-label="Trim region"
    onpointerdown={down}
    onpointermove={move}
    onpointerup={up}
    onpointercancel={() => (drag = null)}
  >
    <path d={bars} stroke={color} stroke-width="2.2" stroke-linecap="round" />
    <rect class="out" x="0" y="0" width={x(s)} height={H} />
    <rect class="out" x={x(e)} y="0" width={Math.max(0, W - x(e))} height={H} />
    <line class="marker" data-marker="start" x1={x(s)} x2={x(s)} y1="0" y2={H} />
    <line class="marker" data-marker="end" x1={x(e)} x2={x(e)} y1="0" y2={H} />
  </svg>
  <div class="fields">
    <label>
      <span class="d-label">Start</span>
      <input class="d-input num" type="number" min="0" step="0.01" aria-label="Trim start (seconds)" value={round(s)} onchange={(ev) => field('start', ev.currentTarget.value)} />
    </label>
    <label>
      <span class="d-label">End</span>
      <input class="d-input num" type="number" min="0" step="0.01" placeholder="end of file" aria-label="Trim end (seconds)" value={end == null && !drag ? '' : round(e)} onchange={(ev) => field('end', ev.currentTarget.value)} />
    </label>
  </div>
</div>

<style>
  .trim {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  svg {
    width: 100%;
    height: 72px;
    border-radius: 8px;
    background: var(--bg);
    border: 1px solid var(--line);
    cursor: ew-resize;
    touch-action: none;
  }
  .out {
    fill: var(--surface);
    opacity: 0.72;
  }
  .marker {
    stroke: var(--accent);
    stroke-width: 3;
    vector-effect: non-scaling-stroke;
  }
  .fields {
    display: flex;
    gap: 12px;
  }
  label {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .num {
    height: 30px;
    font-family: var(--font-mono);
    font-size: 12px;
  }
</style>
