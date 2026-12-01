<script lang="ts">
  /**
   * Restart, back 5 s, forward 5 s and stop as one segmented mini-pill. `narrow` keeps only
   * restart and stop. The buttons never toggle play: they are not inside the tile's click target.
   */
  let {
    stopped,
    narrow = false,
    onrestart,
    onskip,
    onstop,
  }: {
    stopped: boolean;
    narrow?: boolean;
    onrestart: () => void;
    onskip: (seconds: number) => void;
    onstop: () => void;
  } = $props();

  const stop = (fn: () => void) => (e: MouseEvent) => {
    e.stopPropagation();
    fn();
  };
</script>

<div class="cluster" role="group" aria-label="Transport">
  <button type="button" aria-label="Restart" title="Restart" onclick={stop(onrestart)}>
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 5v14M19 5L8.5 12 19 19z" /></svg>
  </button>
  {#if !narrow}
    <button type="button" aria-label="Back 5 seconds" title="Back 5 seconds" onclick={stop(() => onskip(-5))}>
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6.1 8.1A7.5 7.5 0 1 0 12 5.5M14.5 3L12 5.5 14.5 8" /><text x="12" y="16.2" text-anchor="middle" font-size="9.5" font-weight="700" fill="currentColor" stroke="none">5</text></svg>
    </button>
    <button type="button" aria-label="Forward 5 seconds" title="Forward 5 seconds" onclick={stop(() => onskip(5))}>
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M17.9 8.1A7.5 7.5 0 1 1 12 5.5M9.5 3L12 5.5 9.5 8" /><text x="12" y="16.2" text-anchor="middle" font-size="9.5" font-weight="700" fill="currentColor" stroke="none">5</text></svg>
    </button>
  {/if}
  <button type="button" aria-label="Stop" title="Stop" disabled={stopped} onclick={stop(onstop)}>
    <svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="5" y="5" width="14" height="14" rx="2.5" /></svg>
  </button>
</div>

<style>
  .cluster {
    flex: none;
    display: flex;
    align-items: center;
    border-radius: 8px;
    background: var(--raised);
    pointer-events: auto;
  }
  button {
    width: 24px;
    height: 24px;
    padding: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--sec);
    cursor: pointer;
  }
  button:hover:not(:disabled) {
    background: var(--line);
    color: var(--text);
  }
  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  button:disabled {
    opacity: 0.4;
    cursor: default;
  }
</style>
