<script lang="ts">
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { transport } from '../lib/stores';
  import { timerFontSize } from './fontSize';

  let height = $state(window.innerHeight);

  // Urgency only means something while a pad is playing; at idle the clock rests at 00:00.
  const live = $derived(($transport?.activeVoices ?? 0) > 0);
  const urgency = $derived(live ? ($transport?.urgency ?? 'normal') : 'normal');
  const blinking = $derived(urgency === 'blink');

  // Last 5 s: alpha alternates 1.0 / 0.45 every 400 ms, starting on 1.0.
  let dim = $state(false);
  $effect(() => {
    if (!blinking) return;
    dim = false;
    const t = setInterval(() => (dim = !dim), 400);
    return () => {
      clearInterval(t);
      dim = false;
    };
  });

  function close() {
    try {
      void getCurrentWindow().close();
    } catch {
      // Not inside a Tauri window (plain browser demo): nothing to close.
    }
  }
</script>

<svelte:window bind:innerHeight={height} />

<div class="card" data-tauri-drag-region>
  <span
    class="time {urgency}"
    style:font-size="{timerFontSize(height)}px"
    style:opacity={blinking && dim ? 0.45 : 1}>{$transport?.formattedRemaining ?? '00:00'}</span
  >
  <button class="close" aria-label="Close timer" onclick={close}>
    <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18" /></svg>
  </button>
</div>

<style>
  :global(body) {
    overflow: hidden;
    user-select: none;
  }
  .card {
    position: fixed;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    box-sizing: border-box;
    border: 1px solid var(--line2);
    background: var(--surface);
  }
  /* Clicks on the digits fall through to the card so dragging them moves the window. */
  .time {
    pointer-events: none;
    font-family: var(--font-mono);
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    letter-spacing: -0.04em;
    line-height: 1;
    color: var(--accent);
  }
  .time.warn {
    color: #f2a33b;
  }
  .time.critical,
  .time.blink {
    color: #ff6b70;
  }
  :global(:root[data-theme='light']) .time.warn {
    color: var(--amber);
  }
  :global(:root[data-theme='light']) .time.critical,
  :global(:root[data-theme='light']) .time.blink {
    color: var(--red);
  }
  .close {
    position: absolute;
    top: 4px;
    right: 4px;
    width: 20px;
    height: 20px;
    padding: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--ter);
    cursor: pointer;
    opacity: 0;
  }
  .card:hover .close,
  .close:focus-visible {
    opacity: 1;
  }
  .close:hover {
    background: var(--raised);
    color: var(--text);
  }
</style>
