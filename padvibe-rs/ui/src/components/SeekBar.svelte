<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { formatTime } from '../lib/format';
  import { throttleFrame } from '../lib/throttle';

  /**
   * A thin progress bar along the bottom edge of a pad tile that is also a slider. The visible bar is
   * 3 px (6 px with a thumb on hover or focus); the element itself is a taller invisible hit area.
   * Colors come from --wave-rest / --wave-played on an ancestor.
   */
  let {
    progress,
    live,
    position,
    duration,
    onseek,
    onskip,
  }: {
    progress: number;
    /** The pad is playing or paused: its progress will move on its own after a seek. */
    live: boolean;
    position: number;
    duration: number;
    onseek: (fraction: number) => void;
    onskip: (seconds: number) => void;
  } = $props();

  let track: HTMLElement;
  let dragging = $state(false);
  // While the pointer is down the bar shows the pointer, not the stale playhead. After the release
  // a live pad keeps showing it until the engine's next position arrives (or 250 ms); a stopped pad
  // reports no progress, so the bar goes back to what the engine reports at once.
  let scrub = $state<number | null>(null);
  let hold: ReturnType<typeof setTimeout> | undefined;
  const shown = $derived(scrub ?? progress);
  const pct = $derived(Math.round(shown * 1000) / 10);

  // One IPC per animation frame while dragging; the release sends the last value at once.
  // `discard` drops a pending call when the drag is cancelled or the bar goes away (its pad may be gone).
  let discard = false;
  const send = throttleFrame((f: number) => {
    if (!discard) onseek(f);
  });

  $effect(() => {
    progress;
    if (!untrack(() => dragging)) release();
  });
  const release = () => {
    clearTimeout(hold);
    scrub = null;
  };
  function abort() {
    if (!dragging) return;
    discard = true;
    dragging = false;
    release();
  }
  onDestroy(() => {
    discard = true;
    clearTimeout(hold);
  });

  function fraction(e: MouseEvent) {
    const r = track.getBoundingClientRect();
    return r.width > 0 ? Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)) : 0;
  }

  function down(e: PointerEvent) {
    if (e.button !== 0) return;
    e.stopPropagation();
    (e.currentTarget as HTMLElement).setPointerCapture?.(e.pointerId);
    discard = false;
    clearTimeout(hold); // a new drag during the hold of the last one
    dragging = true;
    scrub = fraction(e);
    send(scrub);
  }
  function move(e: PointerEvent) {
    if (!dragging) return;
    scrub = fraction(e);
    send(scrub);
  }
  function up(e: PointerEvent) {
    if (!dragging) return;
    dragging = false;
    scrub = fraction(e);
    send(scrub);
    send.flush();
    if (live) hold = setTimeout(release, 250);
    else release();
  }

  function onkeydown(e: KeyboardEvent) {
    const act: Record<string, () => void> = {
      ArrowLeft: () => onskip(-5),
      ArrowRight: () => onskip(5),
      Home: () => onseek(0),
      End: () => onseek(1),
    };
    if (!act[e.key]) return;
    e.preventDefault();
    e.stopPropagation();
    act[e.key]();
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div
  class="seek"
  class:drag={dragging}
  role="slider"
  tabindex="0"
  aria-label="Seek"
  aria-valuemin="0"
  aria-valuemax={Math.round(duration)}
  aria-valuenow={Math.round(position)}
  aria-valuetext="{formatTime(position)} of {formatTime(duration)}"
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  onpointercancel={abort}
  onlostpointercapture={abort}
  onclick={(e) => e.stopPropagation()}
  {onkeydown}
>
  <div class="track" bind:this={track}>
    <div class="fill" style:width="{pct}%"></div>
    <div class="thumb" style:left="{pct}%"></div>
  </div>
</div>

<style>
  .seek {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 16px;
    cursor: pointer;
    touch-action: none;
    outline: none;
  }
  .track {
    position: absolute;
    left: 10px;
    right: 10px;
    bottom: 4px;
    height: 3px;
    border-radius: 3px;
    background: var(--wave-rest);
    transition: height 0.12s ease, bottom 0.12s ease;
  }
  .fill {
    height: 100%;
    border-radius: inherit;
    background: var(--wave-played);
  }
  .thumb {
    position: absolute;
    top: 50%;
    width: 10px;
    height: 10px;
    margin: -5px 0 0 -5px;
    border-radius: 50%;
    background: var(--wave-played);
    box-shadow: 0 0 0 2px var(--surface);
    opacity: 0;
    transition: opacity 0.12s ease;
  }
  .seek:hover .track,
  .seek:focus-visible .track,
  .seek.drag .track {
    bottom: 3px;
    height: 6px;
  }
  .seek:hover .thumb,
  .seek:focus-visible .thumb,
  .seek.drag .thumb {
    opacity: 1;
  }
  .seek:focus-visible .thumb {
    box-shadow: 0 0 0 2px var(--surface), 0 0 0 4px var(--accent);
  }
  @media (prefers-reduced-motion: reduce) {
    .track,
    .thumb {
      transition: none;
    }
  }
</style>
