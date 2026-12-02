<script lang="ts">
  import { onDestroy } from 'svelte';
  import type { Readable } from 'svelte/store';
  import FaderControl from './FaderControl.svelte';
  import LevelMeter from './LevelMeter.svelte';

  interface Props {
    name: string;
    volume: number;
    cc?: string;
    master?: boolean;
    meters: { channel: 'l' | 'r' | 'max'; scale?: number }[];
    onvolume: (v: number) => void;
    onname?: () => void;
    /** Meter feed; the master bus by default. */
    feed?: Readable<{ peakL: number; peakR: number } | null>;
  }
  let { name, volume, cc = '', master = false, meters, onvolume, onname, feed }: Props = $props();

  // what the fader draws (the dragged value while dragging); starts at the stored one
  // svelte-ignore state_referenced_locally
  let shown = $state(volume);
  // A mapped fader that moved without the mouse (a MIDI controller, the API) pulses its CC label.
  let pulse = $state(false);
  let pulseTimer: ReturnType<typeof setTimeout> | undefined;
  function external() {
    if (!cc) return;
    pulse = true;
    clearTimeout(pulseTimer);
    pulseTimer = setTimeout(() => (pulse = false), 350);
  }
  onDestroy(() => clearTimeout(pulseTimer));
</script>

<div class="strip" class:master>
  {#if onname}
    <button class="name" dir="auto" onclick={onname} title="Fader settings">{name}</button>
  {:else}
    <div class="name" dir="auto">{name}</div>
  {/if}
  <div class="row">
    <FaderControl {name} value={volume} {onvolume} onexternal={external} bind:shown />
    {#each meters as m}
      {#if master}
        <!-- the master: a segmented stereo meter, L and R labelled -->
        <div class="meter">
          <LevelMeter channel={m.channel} scale={m.scale} segmented width={9} height={186} {feed} />
          <span class="ch">{m.channel.toUpperCase()}</span>
        </div>
      {:else}
        <LevelMeter channel={m.channel} scale={m.scale} {feed} />
      {/if}
    {/each}
  </div>
  <div class="pct">{Math.round(shown * 100)}%</div>
  <div class="cc" class:pulse>{cc}</div>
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
  .meter {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
  }
  .ch {
    font-family: var(--font-mono);
    font-size: 9.5px;
    font-weight: 600;
    line-height: 12px;
    color: var(--sec);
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
    transition: color 350ms ease-out;
  }
  .cc.pulse {
    color: var(--accent);
    transition: none;
  }
  @media (prefers-reduced-motion: reduce) {
    .cc {
      transition: none;
    }
  }
</style>
