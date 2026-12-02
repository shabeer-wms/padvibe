<script lang="ts">
  import { formatClock } from '../lib/format';
  import Graph from './Graph.svelte';
  import { WINDOW_MS, type Marker, type Sample } from './history';

  let {
    samples,
    markers,
    now,
    target,
    showListeners,
  }: { samples: Sample[]; markers: Marker[]; now: number; target: number | null; showListeners: boolean } = $props();

  const L = '#2fbf71';
  const R = '#4ea1ff';
  const pts = (pick: (s: Sample) => number | null) => samples.map((s) => ({ t: s.t, v: pick(s) }));
  const kbpsMax = $derived(Math.max(1, (target ?? 0) * 1.25, ...samples.map((s) => s.kbps ?? 0)));
  const listenersMax = $derived(Math.max(5, Math.ceil(Math.max(...samples.map((s) => s.listeners ?? 0)) * 1.2)));
  const COUNTS = $derived({
    overrun: markers.filter((m) => m.kind === 'overrun').length,
    reconnect: markers.filter((m) => m.kind === 'reconnect').length,
  });
</script>

<section class="graphs" aria-label="Stream graphs">
  <div class="cap">LAST 5 MINUTES</div>
  <Graph
    label="Program level"
    series={[
      { name: 'L', color: L, pts: pts((s) => s.l), area: true },
      { name: 'R', color: R, pts: pts((s) => s.r) },
    ]}
    min={-60}
    max={0}
    {now}
    fmt={(v) => (v <= -60 ? '-∞ dB' : `${v.toFixed(1)} dB`)}
  />
  <Graph
    label="Throughput"
    series={[{ name: 'kbps', color: 'var(--accent)', pts: pts((s) => s.kbps), area: true }]}
    min={0}
    max={kbpsMax}
    {now}
    fmt={(v) => `${Math.round(v)} kbps`}
    ref={target ? { v: target, label: `target ${target}` } : null}
  />
  {#if showListeners}
    <Graph
      label="Listeners"
      series={[{ name: 'listeners', color: 'var(--green)', pts: pts((s) => s.listeners), step: true }]}
      min={0}
      max={listenersMax}
      {now}
      fmt={(v) => String(Math.round(v))}
      height={52}
    />
  {/if}
  <div class="markers">
    <div class="mcap">
      <span>Events</span>
      <span class="key overrun">{COUNTS.overrun} overrun{COUNTS.overrun === 1 ? '' : 's'}</span>
      <span class="key reconnect">{COUNTS.reconnect} reconnect{COUNTS.reconnect === 1 ? '' : 's'}</span>
    </div>
    <div class="strip" role="list" aria-label="Overruns and reconnects">
      {#each markers as m, i (i + ':' + m.t)}
        <span
          class="mark {m.kind}"
          role="listitem"
          style:left="{((m.t - (now - WINDOW_MS)) / WINDOW_MS) * 100}%"
          title="{m.kind === 'overrun' ? 'Overrun' : 'Reconnect'} at {formatClock(m.t)}"
          aria-label="{m.kind === 'overrun' ? 'Overrun' : 'Reconnect'} at {formatClock(m.t)}"
        ></span>
      {/each}
    </div>
  </div>
</section>

<style>
  .graphs {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
  }
  .cap {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.7px;
    color: var(--sec);
  }
  .mcap {
    display: flex;
    gap: 10px;
    margin-bottom: 4px;
    font-size: 11px;
    font-weight: 600;
    color: var(--sec);
  }
  .mcap > :first-child {
    flex: 1;
  }
  .key::before {
    content: '';
    display: inline-block;
    width: 3px;
    height: 10px;
    margin-right: 5px;
    vertical-align: -1px;
    border-radius: 1px;
  }
  .key.overrun::before,
  .mark.overrun {
    background: var(--amber);
  }
  .key.reconnect::before,
  .mark.reconnect {
    background: var(--red);
  }
  .strip {
    position: relative;
    height: 16px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--raised);
    overflow: hidden;
  }
  .mark {
    position: absolute;
    top: 2px;
    bottom: 2px;
    width: 3px;
    margin-left: -1px;
    border-radius: 1px;
  }
</style>
