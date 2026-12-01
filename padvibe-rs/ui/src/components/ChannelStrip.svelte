<script lang="ts">
  import LevelMeter from './LevelMeter.svelte';

  interface Props {
    name: string;
    volume: number;
    cc?: string;
    master?: boolean;
    meters: { channel: 'l' | 'r' | 'max'; scale?: number }[];
    onvolume: (v: number) => void;
    onname?: () => void;
  }
  let { name, volume, cc = '', master = false, meters, onvolume, onname }: Props = $props();

  const H = 200;
  const THUMB = 10;
  let dragging = $state<number | null>(null);
  const v = $derived(dragging ?? volume);

  function setFrom(e: PointerEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    dragging = Math.min(1, Math.max(0, 1 - (e.clientY - r.top - THUMB / 2) / (H - THUMB)));
    onvolume(dragging);
  }
  function onkeydown(e: KeyboardEvent) {
    const step = e.key === 'PageUp' || e.key === 'PageDown' ? 0.1 : e.shiftKey ? 0.1 : 0.01;
    const dir = e.key === 'ArrowUp' || e.key === 'ArrowRight' || e.key === 'PageUp' ? 1
      : e.key === 'ArrowDown' || e.key === 'ArrowLeft' || e.key === 'PageDown' ? -1 : 0;
    if (!dir) return;
    e.preventDefault();
    onvolume(Math.min(1, Math.max(0, Math.round((volume + dir * step) * 100) / 100)));
  }
</script>

<div class="strip" class:master>
  {#if onname}
    <button class="name" dir="auto" onclick={onname} title="Fader settings">{name}</button>
  {:else}
    <div class="name" dir="auto">{name}</div>
  {/if}
  <div class="row">
    <div
      class="fader"
      role="slider"
      tabindex="0"
      aria-label="{name} volume"
      aria-orientation="vertical"
      aria-valuemin="0"
      aria-valuemax="100"
      aria-valuenow={Math.round(v * 100)}
      onpointerdown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        setFrom(e);
      }}
      onpointermove={(e) => dragging !== null && setFrom(e)}
      onpointerup={() => (dragging = null)}
      onpointercancel={() => (dragging = null)}
      {onkeydown}
    >
      <div class="track"></div>
      <div class="fill" style:height="{Math.round(v * H)}px"></div>
      <div class="thumb" style:top="{Math.round((1 - v) * (H - THUMB))}px"><i></i></div>
    </div>
    {#each meters as m}
      <LevelMeter channel={m.channel} scale={m.scale} height={H} />
    {/each}
  </div>
  <div class="pct">{Math.round(v * 100)}%</div>
  <div class="cc">{cc}</div>
</div>

<style>
  .strip {
    flex: 0 1 62px;
    min-width: 52px;
    padding: 10px 0 8px;
    border-radius: 10px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
  }
  .strip.master {
    flex: 0 0 98px;
    background: var(--raised);
  }
  .name {
    width: 100%;
    padding: 0 4px;
    border: 0;
    background: transparent;
    font: inherit;
    font-size: 11.5px;
    font-weight: 600;
    line-height: 1.5;
    text-align: center;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--text);
  }
  button.name {
    cursor: pointer;
  }
  button.name:hover {
    color: var(--accent);
  }
  .row {
    display: flex;
    gap: 6px;
    height: 200px;
  }
  .fader {
    position: relative;
    width: 24px;
    height: 200px;
    cursor: pointer;
    touch-action: none;
    border-radius: 4px;
  }
  .fader:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .track,
  .fill {
    position: absolute;
    left: 9px;
    width: 6px;
    border-radius: 3px;
  }
  .track {
    top: 0;
    height: 200px;
    background: var(--track);
  }
  .fill {
    bottom: 0;
    background: var(--accent);
  }
  .thumb {
    position: absolute;
    left: 0;
    width: 24px;
    height: 10px;
    box-sizing: border-box;
    border-radius: 3px;
    background: var(--thumb);
    border: 1px solid var(--line2);
  }
  .thumb i {
    position: absolute;
    left: 4px;
    right: 4px;
    top: 3px;
    height: 2px;
    border-radius: 1px;
    background: var(--accent);
  }
  .pct {
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--sec);
  }
  .cc {
    font-family: var(--font-mono);
    font-size: 10px;
    color: var(--ter);
    height: 12px;
  }
</style>
