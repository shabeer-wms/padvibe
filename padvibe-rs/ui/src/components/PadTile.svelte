<script lang="ts" module>
  import { WaveformCache } from '../lib/waveforms';
  const waveforms = new WaveformCache();
</script>

<script lang="ts">
  import {
    assignFile, clearPad, playPad, renamePad, restartPad, seekPad, skipPad, stopPad,
  } from '../lib/api';
  import { act } from '../lib/act';
  import { confirm, openPadSettings, pickAudioFile } from '../lib/dialogs';
  import { formatTime } from '../lib/format';
  import { isComposing } from '../lib/keyboard';
  import { pushNotice } from '../lib/stores';
  import { padHue } from '../lib/theme';
  import type { PadView } from '../lib/types';
  import ContextMenu from './ContextMenu.svelte';
  import WaveformCanvas from './WaveformCanvas.svelte';

  /** `pad` already carries the live transport state; `index` is its slot in the active bank. */
  let { pad, index }: { pad: PadView; index: number } = $props();

  const COMPACT_BELOW = 150;
  let width = $state(0);
  let hover = $state(false);
  let focused = $state(false);
  let renaming = $state(false);
  let menu = $state<{ x: number; y: number } | null>(null);
  let scrub = $state<number | null>(null);
  let peaks = $state<number[] | null>(null);
  let renameInput = $state<HTMLInputElement>();

  const empty = $derived(pad.state === 'empty');
  const active = $derived(pad.state === 'playing' || pad.state === 'paused');
  const progress = $derived(
    active && pad.durationSeconds > 0 ? Math.min(1, pad.positionSeconds / pad.durationSeconds) : 0,
  );
  const timeText = $derived(
    active
      ? `${formatTime(pad.positionSeconds)} / ${formatTime(pad.durationSeconds)}`
      : formatTime(pad.durationSeconds),
  );
  // width 0 means "not measured yet", which is not compact
  const compact = $derived(width > 0 && width < COMPACT_BELOW);
  const showExtras = $derived(!empty && !renaming && !compact && (hover || focused));

  // A derived string, so the effect re-runs when the path changes, not on every transport tick
  // that hands this tile a new `pad` object (which would reset and redraw the waveform each time).
  const path = $derived(pad.path);
  $effect(() => {
    peaks = null;
    if (!path) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    const load = async () => {
      const p = await waveforms.get(path);
      if (!live) return;
      if (p) peaks = p;
      else timer = setTimeout(load, 3000);
    };
    load();
    return () => {
      live = false;
      clearTimeout(timer);
    };
  });

  $effect(() => {
    if (renaming) {
      renameInput?.focus();
      renameInput?.select();
    }
  });

  async function assign() {
    try {
      const path = await pickAudioFile();
      if (path) act(assignFile(index, path));
    } catch (e) {
      pushNotice(String((e as Error)?.message ?? e));
    }
  }

  function commitRename(value: string) {
    if (!renaming) return;
    renaming = false;
    const name = value.trim();
    if (name && name !== pad.name) act(renamePad(index, name));
  }

  async function clear() {
    if (await confirm('Clear pad', `Remove "${pad.name}" from this pad?`, 'Clear')) act(clearPad(index));
  }

  const menuItems = $derived([
    { label: empty ? 'Assign file' : 'Replace file', onselect: assign },
    { label: 'Rename', onselect: () => (renaming = true), disabled: empty },
    { label: 'Pad settings', onselect: () => openPadSettings(index) },
    { label: 'Clear pad', onselect: clear, disabled: empty, danger: true },
  ]);
</script>

<div
  class="tile {pad.state}"
  data-pad={index}
  style:--h={padHue(pad.color ?? index)}
  bind:clientWidth={width}
  onmouseenter={() => (hover = true)}
  onmouseleave={() => (hover = false)}
  onfocusin={(e) => (focused = (e.target as Element).matches(':focus-visible'))}
  onfocusout={(e) => {
    if (!e.currentTarget.contains(e.relatedTarget as Node | null)) focused = false;
  }}
  oncontextmenu={(e) => {
    e.preventDefault();
    menu = { x: e.clientX, y: e.clientY };
  }}
  role="presentation"
>
  {#if !empty}<WaveformCanvas {peaks} {progress} tone="{pad.state}/{pad.color ?? index}" />{/if}

  <button
    class="hit"
    aria-label={empty ? `Assign sample to pad ${index + 1}` : pad.name}
    onclick={() => (empty ? assign() : act(playPad(index)))}
  ></button>

  <div class="content">
    <div class="top">
      <span class="dot"></span>
      {#if renaming}
        <input
          class="rename"
          dir="auto"
          bind:this={renameInput}
          value={pad.name}
          onkeydown={(e) => {
            e.stopPropagation();
            if (isComposing(e)) return; // the Enter that confirms an IME candidate is not a commit
            if (e.key === 'Enter') commitRename(e.currentTarget.value);
            else if (e.key === 'Escape') renaming = false;
          }}
          onblur={(e) => commitRename(e.currentTarget.value)}
        />
      {:else}
        <div class="name" dir="auto">{empty ? 'Empty' : pad.name}</div>
      {/if}
      {#if pad.keyboardShortcut}<div class="key">{pad.keyboardShortcut.toUpperCase()}</div>{/if}
    </div>

    {#if empty}
      <div class="assign">
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14" /></svg>
        Assign sample
      </div>
    {/if}

    <div class="bottom">
      {#if pad.state === 'playing'}
        <svg class="glyph pause" width="12" height="12" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="6" y="5" width="4" height="14" rx="1" /><rect x="14" y="5" width="4" height="14" rx="1" /></svg>
      {:else if !empty}
        <svg class="glyph play" class:pulse={pad.state === 'starting'} width="12" height="12" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M7 4.5v15l12-7.5z" /></svg>
      {/if}
      {#if !empty}<span class="time">{timeText}</span>{/if}
      <span class="spacer"></span>
      {#if pad.isLooping}
        <svg class="loop" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-label="Loop"><path d="M17 2l4 4-4 4M3 11V9a3 3 0 0 1 3-3h15M7 22l-4-4 4-4M21 13v2a3 3 0 0 1-3 3H3" /></svg>
      {/if}
    </div>
  </div>

  <div class="progress" style:width="{Math.round(progress * 100)}%"></div>

  {#if showExtras}
    <div class="extras">
      <div class="btns">
        <button aria-label="Restart" onclick={() => act(restartPad(index))}>
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 5v14M20 5L9 12l11 7z" /></svg>
        </button>
        <button aria-label="Back 5 seconds" onclick={() => act(skipPad(index, -5))}>−5s</button>
        <button aria-label="Forward 5 seconds" onclick={() => act(skipPad(index, 5))}>+5s</button>
        <button aria-label="Stop" onclick={() => act(stopPad(index))}>
          <svg width="12" height="12" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="5" y="5" width="14" height="14" rx="2" /></svg>
        </button>
      </div>
      <input
        type="range"
        min="0"
        max="1000"
        aria-label="Seek"
        value={scrub ?? Math.round(progress * 1000)}
        oninput={(e) => (scrub = Number(e.currentTarget.value))}
        onchange={(e) => {
          act(seekPad(index, Number(e.currentTarget.value) / 1000));
          scrub = null;
        }}
      />
    </div>
  {/if}

  {#if menu}
    <ContextMenu x={menu.x} y={menu.y} items={menuItems} onclose={() => (menu = null)} />
  {/if}
</div>

<style>
  .tile {
    --hue: hsl(var(--h) var(--pad-s) var(--pad-l));
    --wave-rest: hsl(var(--h) var(--pad-dim-s) var(--pad-dim-l) / var(--pad-dim-a));
    --wave-played: var(--hue);
    --dot: var(--hue);
    position: relative;
    height: 132px;
    border-radius: var(--r-tile);
    overflow: hidden;
    background: var(--surface);
    border: 1px solid var(--line);
    color: var(--text);
  }
  .tile:hover {
    border-color: var(--line2);
  }
  .tile.playing {
    --wave-rest: var(--playing-wave-dim);
    --wave-played: var(--green);
    --dot: var(--green);
    background: var(--playing-bg);
    border-color: var(--green);
  }
  .tile.empty {
    --dot: var(--line2);
    background: transparent;
    border-style: dashed;
    border-color: var(--line2);
  }

  .hit {
    position: absolute;
    inset: 0;
    width: 100%;
    padding: 0;
    border: 0;
    background: transparent;
    cursor: pointer;
  }
  .hit:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
    border-radius: var(--r-tile);
  }

  .content {
    position: absolute;
    inset: 0;
    padding: 11px 11px 10px;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    pointer-events: none;
  }
  .top {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 4px;
    background: var(--dot);
    flex: none;
  }
  .name,
  .rename {
    flex: 1;
    min-width: 0;
    font-size: 12.5px;
    font-weight: 600;
  }
  .name {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    /* a little vertical room so joined and stacked glyphs (Arabic, Malayalam) are not clipped */
    line-height: 1.5;
  }
  .empty .name {
    color: var(--ter);
  }
  .rename {
    pointer-events: auto;
    height: 22px;
    padding: 0 6px;
    border: 1px solid var(--accent);
    border-radius: 5px;
    background: var(--bg);
    color: var(--text);
    font-family: inherit;
    outline: none;
  }
  .key {
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border-radius: 5px;
    border: 1px solid var(--line2);
    font-family: var(--font-mono);
    font-size: 10.5px;
    font-weight: 500;
    color: var(--sec);
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .playing .key {
    border-color: var(--green);
  }
  .assign {
    align-self: center;
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--ter);
  }
  .bottom {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 16px;
    color: var(--sec);
  }
  .playing .glyph,
  .playing .time {
    color: var(--green);
  }
  .time {
    font-family: var(--font-mono);
    font-size: 11px;
  }
  .spacer {
    flex: 1;
  }
  .glyph.pulse {
    opacity: 0.5;
    animation: pulse 1s ease-in-out infinite;
  }
  @keyframes pulse {
    50% {
      opacity: 1;
    }
  }
  .progress {
    position: absolute;
    left: 0;
    bottom: 0;
    height: 2px;
    background: var(--wave-played);
  }

  .extras {
    position: absolute;
    left: 8px;
    right: 8px;
    top: 38px;
    bottom: 30px;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    border-radius: 8px;
    background: color-mix(in srgb, var(--surface) 82%, transparent);
    /* clicks on the empty overlay fall through to the tile's play target */
    pointer-events: none;
  }
  .btns,
  .extras input {
    pointer-events: auto;
  }
  .btns {
    display: flex;
    gap: 6px;
  }
  .btns button {
    min-width: 30px;
    height: 26px;
    padding: 0 6px;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: 7px;
    border: 1px solid var(--line2);
    background: var(--raised);
    color: var(--text);
    font-family: var(--font-mono);
    font-size: 10.5px;
    cursor: pointer;
  }
  .btns button:hover {
    border-color: var(--accent);
  }
  .extras input[type='range'] {
    width: 100%;
    margin: 0;
    accent-color: var(--accent);
  }
</style>
