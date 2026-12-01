<script lang="ts">
  import { dismissNotice, notices } from '../lib/stores';

  const SHOW_MS = 5000;
  function autodismiss(_: HTMLElement, id: number) {
    const t = setTimeout(() => dismissNotice(id), SHOW_MS);
    return { destroy: () => clearTimeout(t) };
  }
</script>

<div class="toasts" role="status" aria-live="polite">
  {#each $notices as n (n.id)}
    <button class="toast" use:autodismiss={n.id} onclick={() => dismissNotice(n.id)} dir="auto">{n.text}</button>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    left: 50%;
    bottom: 64px;
    transform: translateX(-50%);
    z-index: 200;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    pointer-events: none;
  }
  .toast {
    pointer-events: auto;
    max-width: min(520px, 90vw);
    padding: 9px 14px;
    border-radius: var(--r-btn);
    border: 1px solid var(--line2);
    background: var(--raised);
    color: var(--text);
    font: inherit;
    font-size: 12.5px;
    line-height: 1.4;
    text-align: start;
    cursor: pointer;
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.28);
  }
</style>
