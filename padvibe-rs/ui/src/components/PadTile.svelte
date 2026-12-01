<script lang="ts" module>
  import { WaveformCache } from '../lib/waveforms';
  const waveforms = new WaveformCache();
</script>

<script lang="ts">
  import {
    addFader, assignFile, assignPadFader, clearPad, playPad, removePad, renamePad, restartPad,
    seekPad, setPadBackground, setPadLooping, skipPad, stopPad, updatePadVolume,
  } from '../lib/api';
  import { act } from '../lib/act';
  import { confirm, openPadSettings, pickAudioFile, prompt } from '../lib/dialogs';
  import { formatTime } from '../lib/format';
  import { isComposing } from '../lib/keyboard';
  import { pushNotice, state as appState } from '../lib/stores';
  import { padHue } from '../lib/theme';
  import { BTN, GAP, GLYPH_W, PAD_X, transportLayout } from '../lib/transportLayout';
  import type { PadView } from '../lib/types';
  import ContextMenu, { type MenuItem } from './ContextMenu.svelte';
  import SeekBar from './SeekBar.svelte';
  import TileTransport from './TileTransport.svelte';
  import WaveformCanvas from './WaveformCanvas.svelte';

  /**
   * `pad` already carries the live transport state; `index` is its slot in the active bank.
   * `canRemove` is false for the only pad of a bank.
   */
  let { pad, index, canRemove = true }: { pad: PadView; index: number; canRemove?: boolean } = $props();

  let width = $state(0);
  let hover = $state(false);
  let focused = $state(false);
  let renaming = $state(false);
  let menu = $state<{ x: number; y: number } | null>(null);
  let tileEl: HTMLElement;
  let peaks = $state<number[] | null>(null);
  let renameInput = $state<HTMLInputElement>();

  const empty = $derived(pad.state === 'empty');
  const active = $derived(pad.state === 'playing' || pad.state === 'paused');
  const progress = $derived(
    active && pad.durationSeconds > 0 ? Math.min(1, pad.positionSeconds / pad.durationSeconds) : 0,
  );
  // The transport is never hover-only while the pad is playing or paused. The label comes from the
  // layout, which budgets its width against the very strings drawn.
  const layout = $derived(
    transportLayout({
      width,
      state: pad.state,
      hovered: hover || focused,
      positionText: formatTime(pad.positionSeconds),
      totalText: formatTime(pad.durationSeconds),
    }),
  );
  const timeText = $derived(layout.label);
  // The total is always reachable, also when the label only has room for the position.
  const timeTitle = $derived(
    empty ? undefined : `${formatTime(active ? pad.positionSeconds : 0)} of ${formatTime(pad.durationSeconds)}`,
  );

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
  async function remove() {
    const ok = await confirm(
      'Remove pad',
      'Remove this pad? Its sample is deleted from the library if no other pad uses it.',
      'Remove',
    );
    if (ok) act(removePad(index));
  }
  function newFader() {
    prompt('New fader', '', 'Add').then((value) => {
      const name = value?.trim();
      if (name) act(addFader(name).then((id) => assignPadFader(index, id)));
    });
  }

  const faders = $derived($appState?.faders ?? []);

  const menuItems = $derived.by((): MenuItem[] => {
    const sep: MenuItem = { kind: 'separator' };
    const file: MenuItem[] = [
      { label: empty ? 'Assign file' : 'Replace file', onselect: assign },
      { label: 'Rename', onselect: () => (renaming = true), disabled: empty },
      { label: 'Pad settings…', onselect: () => openPadSettings(index) },
    ];
    const rm: MenuItem = { label: 'Remove pad', onselect: remove, danger: true, disabled: !canRemove };
    if (empty) return [...file, sep, rm];
    return [
      {
        label: pad.state === 'playing' ? 'Pause' : 'Play',
        hint: pad.keyboardShortcut?.toUpperCase(),
        onselect: () => act(playPad(index)),
      },
      { label: 'Restart', onselect: () => act(restartPad(index)) },
      { label: 'Stop', onselect: () => act(stopPad(index)), disabled: pad.state === 'stopped' },
      sep,
      { label: 'Loop', checked: pad.isLooping, onselect: () => act(setPadLooping(index, !pad.isLooping)) },
      {
        label: 'Background pad',
        checked: pad.isBackground,
        onselect: () => act(setPadBackground(index, !pad.isBackground)),
      },
      {
        kind: 'slider',
        label: 'Volume',
        ariaLabel: `${pad.name || 'Pad'} volume`,
        value: pad.volume,
        onchange: (v) => act(updatePadVolume(index, v)),
      },
      {
        kind: 'submenu',
        label: 'Mixer fader',
        items: [
          { label: 'None', checked: !pad.faderId, radio: true, onselect: () => act(assignPadFader(index, null)) },
          ...faders.map((f): MenuItem => ({
            label: f.name,
            checked: pad.faderId === f.id,
            radio: true,
            onselect: () => act(assignPadFader(index, f.id)),
          })),
          { kind: 'separator' },
          { label: 'New fader…', onselect: newFader },
        ],
      },
      sep,
      ...file,
      sep,
      rm,
      { label: 'Clear pad', onselect: clear, danger: true },
    ];
  });
</script>

<div
  bind:this={tileEl}
  class="tile {pad.state}"
  data-pad={index}
  style:--h={padHue(pad.color ?? index)}
  style:--pad-x="{PAD_X}px"
  style:--gap="{GAP}px"
  style:--btn="{BTN}px"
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

  <!-- Space on a focused tile stays "stop all" for the window (see isActivatableTarget). -->
  <button
    class="hit"
    data-space-stops
    title={timeTitle}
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
      {#if pad.isLooping}
        <svg class="loop" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" role="img" aria-label="Loop on"><title>Loop on</title><path d="M17 2l4 4-4 4M3 11V9a3 3 0 0 1 3-3h15M7 22l-4-4 4-4M21 13v2a3 3 0 0 1-3 3H3" /></svg>
      {/if}
      {#if pad.keyboardShortcut}<div class="key">{pad.keyboardShortcut.toUpperCase()}</div>{/if}
    </div>

    {#if empty}
      <div class="assign">
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14" /></svg>
        Assign sample
      </div>
    {/if}

    <!-- invisible until the tile has been measured: the layout of width 0 is a guess -->
    <div class="bottom" class:unmeasured={width === 0}>
      {#if pad.state === 'playing'}
        <svg class="glyph pause" width={GLYPH_W} height={GLYPH_W} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="6" y="5" width="4" height="14" rx="1" /><rect x="14" y="5" width="4" height="14" rx="1" /></svg>
      {:else if !empty}
        <svg class="glyph play" class:pulse={pad.state === 'starting'} width={GLYPH_W} height={GLYPH_W} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M7 4.5v15l12-7.5z" /></svg>
      {/if}
      {#if !empty}<span class="time">{timeText}</span>{/if}
      <span class="spacer"></span>
      {#if layout.pill !== 'none'}
        <TileTransport
          stopped={pad.state === 'stopped'}
          narrow={layout.pill === 'narrow'}
          onrestart={() => act(restartPad(index))}
          onskip={(sec) => act(skipPad(index, sec))}
          onstop={() => act(stopPad(index))}
        />
      {/if}
    </div>
  </div>

  {#if !empty}
    <SeekBar
      progress={progress}
      live={active}
      position={active ? pad.positionSeconds : 0}
      duration={pad.durationSeconds}
      onseek={(f) => act(seekPad(index, f))}
      onskip={(sec) => act(skipPad(index, sec))}
    />
  {/if}

  {#if menu}
    <ContextMenu
      x={menu.x}
      y={menu.y}
      items={menuItems}
      onclose={() => (menu = null)}
      returnTo={() => tileEl.querySelector<HTMLElement>('.hit')}
    />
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
    /* the bottom 16 px belong to the seek bar's hit area */
    padding: 11px var(--pad-x) 16px;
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
    gap: var(--gap);
    height: var(--btn);
    color: var(--sec);
  }
  .bottom.unmeasured {
    visibility: hidden;
  }
  .glyph {
    flex: none;
  }
  .playing .glyph,
  .playing .time {
    color: var(--green);
  }
  .time {
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    font-family: var(--font-mono);
    font-size: 11px;
  }
  .loop {
    flex: none;
    color: var(--sec);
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
</style>
