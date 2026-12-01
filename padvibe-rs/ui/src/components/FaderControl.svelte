<script lang="ts">
  import { createFader } from '../lib/fader.svelte';
  import { formatDb } from '../lib/taper';

  /** A vertical fader. `value` is a position 0..1; `shown` reports what is drawn (the local value while dragging). */
  let {
    name,
    value,
    onvolume,
    onexternal,
    shown = $bindable(),
  }: {
    name: string;
    value: number;
    onvolume: (v: number) => void;
    onexternal?: () => void;
    shown?: number;
  } = $props();

  const f = createFader({
    value: () => value,
    onvolume: (v) => onvolume(v),
    vertical: true,
    thumb: 10,
    onexternal: () => onexternal?.(),
  });
  $effect.pre(() => {
    shown = f.shown;
  });
  const db = $derived(formatDb(f.shown));
</script>

<!-- the tooltip is on the wrapper: a title on the slider itself would be read after aria-valuetext -->
<div class="wrap" title={db}>
<div
  class="fader"
  role="slider"
  tabindex="0"
  aria-label="{name} volume"
  aria-orientation="vertical"
  aria-valuemin="0"
  aria-valuemax="100"
  aria-valuenow={Math.round(f.shown * 100)}
  aria-valuetext={db}
  style:--v={f.shown}
  use:f.action
>
  <div class="track"></div>
  <div class="rail"><div class="fill" class:anim={f.anim}></div></div>
  <div class="travel" class:anim={f.anim}>
    <div class="thumb"><i></i></div>
    {#if f.dragging}<span class="bubble" aria-hidden="true">{db}</span>{/if}
  </div>
</div>
</div>

<style>
  /* Position is drawn with transforms only (no layout), so the ease is cheap and never reflows. */
  .wrap {
    position: relative;
    flex: none;
    width: 24px;
    height: 200px;
  }
  .fader {
    position: absolute;
    inset: 0;
    cursor: pointer;
    touch-action: none;
    user-select: none;
    border-radius: 4px;
  }
  .fader:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .track {
    position: absolute;
    left: 9px;
    top: 0;
    width: 6px;
    height: 200px;
    border-radius: 3px;
    background: var(--track);
  }
  /* the thumb centre runs from 5 px to 195 px: the fill follows it exactly */
  .rail {
    position: absolute;
    left: 9px;
    top: 5px;
    width: 6px;
    height: 190px;
  }
  .fill {
    position: absolute;
    inset: 0;
    border-radius: 3px;
    background: var(--accent);
    transform-origin: bottom;
    transform: scaleY(var(--v));
  }
  .travel {
    position: absolute;
    left: 0;
    top: 0;
    width: 24px;
    height: 10px;
    transform: translateY(calc((1 - var(--v)) * 190px));
  }
  .fill.anim,
  .travel.anim {
    transition: transform 80ms ease-out;
  }
  .thumb {
    position: absolute;
    inset: 0;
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
  .bubble {
    position: absolute;
    left: 50%;
    bottom: calc(100% + 6px);
    transform: translateX(-50%);
    z-index: 5;
    padding: 1px 6px;
    border: 1px solid var(--line2);
    border-radius: 6px;
    background: var(--raised);
    color: var(--text);
    font-family: var(--font-mono);
    font-size: 10.5px;
    line-height: 1.5;
    white-space: nowrap;
    pointer-events: none;
  }
</style>
