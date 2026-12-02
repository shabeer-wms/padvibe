<script lang="ts">
  let { label, onclick }: { label: string; onclick: () => void } = $props();
</script>

<button class="add" aria-label={label} {onclick}>
  <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14" /></svg>
  <span>Add pad</span>
</button>

<style>
  .add {
    height: 132px;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    border: 1px dashed var(--line2);
    border-radius: var(--r-tile);
    background: transparent;
    color: var(--sec);
    font: inherit;
    font-size: 12.5px;
    font-weight: 550;
    cursor: pointer;
  }
  .add:hover,
  .add:focus-visible {
    border-color: var(--accent);
    background: var(--raised);
    color: var(--text);
  }
  .add:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
</style>
