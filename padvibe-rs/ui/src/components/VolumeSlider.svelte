<script lang="ts">
  import { createFader } from '../lib/fader.svelte';
  import { formatDb } from '../lib/taper';

  /**
   * A horizontal volume slider with the same gestures and smoothing as the mixer faders.
   * `value` is a position 0..1; `shown` reports what is drawn (the local value while dragging).
   */
  let {
    label,
    value,
    onvolume,
    size = 'md',
    menu = false,
    shown = $bindable(),
  }: {
    label: string;
    value: number;
    onvolume: (v: number) => void;
    /** `sm` is the compact one for context menus. */
    size?: 'md' | 'sm';
    /** In a menu Up/Down/Home/End navigate the menu. */
    menu?: boolean;
    shown?: number;
  } = $props();

  const f = createFader({
    value: () => value,
    onvolume: (v) => onvolume(v),
    vertical: false,
    get thumb() {
      return size === 'sm' ? 12 : 16;
    },
    get menu() {
      return menu;
    },
  });
  $effect.pre(() => {
    shown = f.shown;
  });
  const db = $derived(formatDb(f.shown));
</script>

<!-- the tooltip is on the wrapper: a title on the slider itself would be read after aria-valuetext -->
<div class="wrap {size}" title={db}>
<div
  class="vs"
  role="slider"
  tabindex="0"
  aria-label={label}
  aria-orientation="horizontal"
  aria-valuemin="0"
  aria-valuemax="100"
  aria-valuenow={Math.round(f.shown * 100)}
  aria-valuetext={db}
  style:--v={f.shown}
  use:f.action
>
  <div class="rail">
    <div class="track"></div>
    <div class="fill" class:anim={f.anim}></div>
  </div>
  <div class="travel" class:anim={f.anim}>
    <div class="thumb"></div>
    {#if f.dragging}<span class="bubble" aria-hidden="true">{db}</span>{/if}
  </div>
</div>
</div>

<style>
  /* Position is drawn with transforms only (no layout), so the ease is cheap and never reflows. */
  .wrap {
    --t: 16px;
    --h: 4px;
    position: relative;
    flex: 1;
    min-width: 0;
    height: 16px;
  }
  .wrap.sm {
    --t: 12px;
    --h: 3px;
    min-width: 88px;
  }
  .vs {
    container-type: inline-size;
    position: absolute;
    inset: 0;
    cursor: pointer;
    touch-action: none;
    user-select: none;
    border-radius: 2px;
  }
  .vs:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 3px;
  }
  /* the thumb centre runs from t/2 to width - t/2: the rail is exactly that long */
  .rail {
    position: absolute;
    left: calc(var(--t) / 2);
    right: calc(var(--t) / 2);
    top: 50%;
    height: var(--h);
    margin-top: calc(var(--h) / -2);
  }
  .track,
  .fill {
    position: absolute;
    inset: 0;
    border-radius: 2px;
  }
  .track {
    background: var(--track);
  }
  .fill {
    background: var(--accent);
    transform-origin: left;
    transform: scaleX(var(--v));
  }
  /* a zero-width anchor moved by v of the travel (width - t, in container units): no box ever reaches
     past the slider, so a narrow parent (a menu row) never gets a horizontal scrollbar */
  .travel {
    position: absolute;
    left: 0;
    width: 0;
    top: 0;
    bottom: 0;
    transform: translateX(calc(var(--v) * (100cqw - var(--t))));
  }
  .fill.anim,
  .travel.anim {
    transition: transform 80ms ease-out;
  }
  .thumb {
    position: absolute;
    left: 0;
    top: 50%;
    width: var(--t);
    height: var(--t);
    margin-top: calc(var(--t) / -2);
    border-radius: 50%;
    background: var(--text);
    box-shadow: var(--shadow-thumb);
  }
  .bubble {
    position: absolute;
    left: calc(var(--t) / 2);
    bottom: calc(100% + 4px);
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
