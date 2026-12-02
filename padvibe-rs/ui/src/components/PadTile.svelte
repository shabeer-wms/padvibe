<script lang="ts" module>
  import { WaveformCache } from '../lib/waveforms';
  const waveforms = new WaveformCache();
</script>

<script lang="ts">
  import { get } from 'svelte/store';
  import {
    addFader, assignFile, assignPadFader, clearPad, movePad, playPad, removePad, renamePad, restartPad,
    seekPad, setPadBackground, setPadColor, setPadLooping, setPadProgram, skipPad, stopPad, triggerPadRestart,
    triggerRelease, updatePadVolume,
  } from '../lib/api';
  import { act } from '../lib/act';
  import { confirm, openPadSettings, pickAudioFile, prompt } from '../lib/dialogs';
  import { formatTime } from '../lib/format';
  import { isComposing } from '../lib/keyboard';
  import { pushNotice, state as appState } from '../lib/stores';
  import { dragTarget, paintColor, paintMode } from '../lib/padModes';
  import { DEFAULT_PAD_COLOR, hexToArgb, padColor, paletteEntries, textOn } from '../lib/theme';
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

  const stopAllKind = $derived(pad.kind === 'stopAll');
  // A stopAll pad has no file, so the core reports it as empty; it is still a working pad.
  const empty = $derived(pad.state === 'empty' && !stopAllKind);
  const active = $derived(pad.state === 'playing' || pad.state === 'paused');
  const fill = $derived(padColor(pad.color, index));
  const ink = $derived(textOn(fill));
  // one string the waveform redraws on; a derived, so transport ticks that change nothing do not
  const tone = $derived(`${pad.state}/${fill}/${ink}`);
  const explicitColor = $derived(pad.color != null && pad.color !== DEFAULT_PAD_COLOR);
  // Settings → Pad remaining: playing / paused pads count down (-m:ss) instead of up.
  const countdown = $derived($appState?.settings?.padRemaining === true);
  const remaining = $derived(Math.max(0, pad.durationSeconds - pad.positionSeconds));
  const urgency = $derived(
    countdown && pad.state === 'playing' && !pad.isLooping
      ? remaining <= 5 ? 'critical' : remaining <= 10 ? 'warn' : ''
      : '',
  );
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
      positionText: countdown ? `-${formatTime(remaining)}` : formatTime(pad.positionSeconds),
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

  async function customColor() {
    const v = await prompt('Pad colour (hex, e.g. #3366cc)', explicitColor ? fill : '', 'Apply');
    if (v == null) return;
    const argb = hexToArgb(v);
    if (argb === null) pushNotice(`Not a hex colour: ${v}`);
    else act(setPadColor(index, argb));
  }

  // ---- clicks, hold, Shift, paint and drag ----
  // A press that moves more than DRAG_PX drags the tile; dropping it on another tile moves it
  // there (empty target), swaps the two (occupied target) or copies it (Alt/Option held).
  const DRAG_PX = 6;
  let press: { x: number; y: number; dragging: boolean; held: boolean } | null = null;
  let swallowClick = false;
  const hold = $derived(pad.playMode === 'hold' && !empty && !stopAllKind);

  function tileAt(x: number, y: number): HTMLElement | null {
    return (document.elementFromPoint?.(x, y) as Element | null)?.closest<HTMLElement>('[data-pad]') ?? null;
  }

  function onpointerdown(e: PointerEvent) {
    swallowClick = false;
    if (e.button !== 0 || get(paintMode)) return;
    (e.currentTarget as HTMLElement).setPointerCapture?.(e.pointerId);
    press = { x: e.clientX, y: e.clientY, dragging: false, held: false };
    // Hold pads play while the pointer is down (not draggable: the press is the trigger).
    if (hold && !e.shiftKey) {
      press.held = true;
      act(playPad(index));
    }
  }
  function onpointermove(e: PointerEvent) {
    if (!press || press.held || empty || stopAllKind) return;
    if (!press.dragging && Math.hypot(e.clientX - press.x, e.clientY - press.y) < DRAG_PX) return;
    press.dragging = true;
    const t = tileAt(e.clientX, e.clientY);
    const to = t ? Number(t.dataset.pad) : null;
    dragTarget.set(to === index ? null : to);
  }
  function onpointerup(e: PointerEvent) {
    const p = press;
    press = null;
    if (!p) return;
    if (p.held) {
      swallowClick = true;
      act(triggerRelease(index));
      return;
    }
    if (!p.dragging) return;
    swallowClick = true;
    dragTarget.set(null);
    const t = tileAt(e.clientX, e.clientY);
    const to = t ? Number(t.dataset.pad) : NaN;
    if (Number.isNaN(to) || to === index) return;
    act(movePad(index, to, e.altKey ? 'copy' : t!.classList.contains('empty') ? 'move' : 'swap'));
  }
  function onpointercancel() {
    if (press?.held) act(triggerRelease(index));
    if (press?.dragging) dragTarget.set(null);
    press = null;
  }

  function onhit(e: MouseEvent) {
    if (swallowClick) {
      swallowClick = false;
      return;
    }
    if (get(paintMode)) return act(setPadColor(index, get(paintColor)));
    if (stopAllKind) return act(playPad(index));
    if (empty) return assign();
    if (e.shiftKey) return act(triggerPadRestart(index));
    act(playPad(index));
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
    const colour: MenuItem = {
      kind: 'submenu',
      label: 'Colour',
      items: [
        { label: 'Default', radio: true, checked: !explicitColor, swatch: padColor(null, index), onselect: () => act(setPadColor(index, null)) },
        ...paletteEntries.map((c): MenuItem => ({
          label: c.name,
          radio: true,
          checked: explicitColor && fill === c.hex,
          swatch: c.hex,
          onselect: () => act(setPadColor(index, c.argb)),
        })),
        { kind: 'separator' },
        { label: 'Custom hex…', onselect: customColor },
      ],
    };
    const file: MenuItem[] = [
      ...(stopAllKind ? [] : [{ label: empty ? 'Add audio' : 'Replace file', onselect: assign }]),
      { label: 'Rename', onselect: () => (renaming = true), disabled: empty },
      { label: 'Pad settings…', onselect: () => openPadSettings(index) },
      colour,
    ];
    const rm: MenuItem = { label: 'Remove pad', onselect: remove, danger: true, disabled: !canRemove };
    if (empty || stopAllKind) return [...file, sep, rm];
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
        label: 'To air',
        checked: pad.sendProgram ?? true,
        onselect: () => act(setPadProgram(index, !(pad.sendProgram ?? true), pad.programVolume ?? 1)),
      },
      {
        kind: 'slider',
        label: 'Air volume',
        ariaLabel: `${pad.name || 'Pad'} air volume`,
        value: pad.programVolume ?? 1,
        onchange: (v) => act(setPadProgram(index, pad.sendProgram ?? true, v)),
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
  class="tile {stopAllKind ? 'stopall' : pad.state}"
  class:drop={$dragTarget === index}
  class:painting={$paintMode}
  data-pad={index}
  style:--fill={fill}
  style:--on={ink}
  style:--on-dim={ink === '#ffffff' ? 'rgba(255, 255, 255, 0.38)' : 'rgba(0, 0, 0, 0.34)'}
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
  {#if !empty && !stopAllKind}<WaveformCanvas {peaks} {progress} {tone} />{/if}

  <!-- Space on a focused tile stays "stop all" for the window (see isActivatableTarget). -->
  <button
    class="hit"
    data-space-stops
    title={$paintMode ? 'Paint this pad' : empty ? 'Add audio' : timeTitle}
    aria-label={empty ? `Add audio to pad ${index + 1}` : pad.name || 'Stop all'}
    onclick={onhit}
    {onpointerdown}
    {onpointermove}
    {onpointerup}
    {onpointercancel}
  ></button>

  <div class="content">
    <div class="top">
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
        <div class="name" dir="auto">{empty ? 'Empty' : pad.name || (stopAllKind ? 'Stop all' : '')}</div>
      {/if}
      {#if pad.isLooping}
        <svg class="loop" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" role="img" aria-label="Loop on"><title>Loop on</title><path d="M17 2l4 4-4 4M3 11V9a3 3 0 0 1 3-3h15M7 22l-4-4 4-4M21 13v2a3 3 0 0 1-3 3H3" /></svg>
      {/if}
      {#if pad.keyboardShortcut}<div class="key">{pad.keyboardShortcut.toUpperCase()}</div>{/if}
    </div>

    {#if empty}
      <div class="assign">
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14" /></svg>
        Add audio
      </div>
    {:else if stopAllKind}
      <div class="stopicon">
        <svg width="30" height="30" viewBox="0 0 24 24" fill="currentColor" role="img" aria-label="Stops everything"><rect x="4" y="4" width="16" height="16" rx="3" /></svg>
      </div>
    {/if}

    <!-- invisible until the tile has been measured: the layout of width 0 is a guess -->
    {#if !stopAllKind}<div class="bottom" class:unmeasured={width === 0}>
      {#if pad.state === 'playing'}
        <svg class="glyph pause" width={GLYPH_W} height={GLYPH_W} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="6" y="5" width="4" height="14" rx="1" /><rect x="14" y="5" width="4" height="14" rx="1" /></svg>
      {:else if !empty}
        <svg class="glyph play" class:pulse={pad.state === 'starting'} width={GLYPH_W} height={GLYPH_W} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M7 4.5v15l12-7.5z" /></svg>
      {/if}
      {#if !empty}<span class="time {urgency}">{timeText}</span>{/if}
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
    </div>{/if}
  </div>

  {#if !empty && !stopAllKind}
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
  /* Full-colour tile: the pad colour fills it, --on (white or near-black) draws everything on top. */
  .tile {
    --wave-rest: var(--on-dim);
    --wave-played: var(--on);
    position: relative;
    height: 132px;
    border-radius: var(--r-tile);
    overflow: hidden;
    background: var(--fill);
    border: 1px solid rgb(0 0 0 / 0.18);
    color: var(--on);
  }
  /* hover tint as an overlay: a filter or transform here would trap the fixed context menu inside */
  .tile::after {
    content: '';
    position: absolute;
    inset: 0;
    background: rgb(255 255 255 / 0.07);
    opacity: 0;
    pointer-events: none;
  }
  .tile:hover::after {
    opacity: 1;
  }
  /* the playing ring sits outside the fill so it reads on every pad colour */
  .tile.playing {
    box-shadow: 0 0 0 2px var(--bg), 0 0 0 4px var(--green);
  }
  .tile.paused {
    box-shadow: 0 0 0 2px var(--bg), 0 0 0 4px var(--line2);
  }
  .tile.empty {
    --wave-rest: var(--line2);
    background: var(--surface);
    border: 1px dashed var(--line2);
    color: var(--ter);
    opacity: 0.85;
  }
  .tile.drop {
    box-shadow: 0 0 0 2px var(--bg), 0 0 0 4px var(--accent);
  }
  .tile.painting .hit {
    cursor: copy;
  }

  .hit {
    position: absolute;
    inset: 0;
    width: 100%;
    padding: 0;
    border: 0;
    background: transparent;
    cursor: pointer;
    touch-action: none;
  }
  .hit:focus-visible {
    outline: 2px solid var(--on);
    outline-offset: -4px;
    border-radius: var(--r-tile);
  }
  .empty .hit:focus-visible {
    outline-color: var(--accent);
  }

  .content {
    /* the transport pill draws with these: translucent on the pad colour */
    --sec: var(--on);
    --text: var(--on);
    --raised: rgb(0 0 0 / 0.2);
    --line: rgb(255 255 255 / 0.18);
    --accent: var(--on);
    position: absolute;
    inset: 0;
    /* the bottom 16 px belong to the seek bar's hit area */
    padding: 11px var(--pad-x) 16px;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    pointer-events: none;
  }
  .empty .content {
    --sec: var(--ter);
    --text: var(--ter);
  }
  .top {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .name,
  .rename {
    flex: 1;
    min-width: 0;
    font-size: 12.5px;
    font-weight: 650;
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
    font-weight: 600;
  }
  .rename {
    pointer-events: auto;
    height: 22px;
    padding: 0 6px;
    border: 1px solid var(--on);
    border-radius: 5px;
    background: var(--fill);
    color: var(--on);
    font-family: inherit;
    outline: none;
  }
  .key {
    min-width: 16px;
    height: 16px;
    padding: 0 4px;
    border-radius: 4px;
    background: rgb(0 0 0 / 0.22);
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 600;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .empty .key {
    background: transparent;
    border: 1px solid var(--line2);
  }
  .assign {
    align-self: center;
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    font-weight: 600;
    color: var(--ter);
  }
  .assign svg {
    color: var(--fill);
  }
  .stopicon {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .bottom {
    display: flex;
    align-items: center;
    gap: var(--gap);
    height: var(--btn);
  }
  .bottom.unmeasured {
    visibility: hidden;
  }
  .glyph {
    flex: none;
  }
  .time {
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    font-family: var(--font-mono);
    font-size: 11px;
    font-weight: 500;
    border-radius: 3px;
  }
  /* last seconds: a chip (box-shadow, so the budgeted label width does not change) */
  .time.warn,
  .time.critical {
    color: #111;
    background: var(--amber);
    box-shadow: 0 0 0 2px var(--amber);
  }
  .time.critical {
    color: #fff;
    background: var(--red);
    box-shadow: 0 0 0 2px var(--red);
  }
  .loop {
    flex: none;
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
