<script lang="ts" module>
  export interface MenuItem {
    label: string;
    onselect: () => void;
    danger?: boolean;
    disabled?: boolean;
  }
</script>

<script lang="ts">
  let { x, y, items, onclose }: { x: number; y: number; items: MenuItem[]; onclose: () => void } =
    $props();

  let el: HTMLDivElement;
  let left = $state(0);
  let top = $state(0);

  $effect(() => {
    const r = el.getBoundingClientRect();
    left = Math.max(4, Math.min(x, window.innerWidth - r.width - 4));
    top = Math.max(4, Math.min(y, window.innerHeight - r.height - 4));
    el.querySelector<HTMLElement>('button:not(:disabled)')?.focus();

    const outside = (e: PointerEvent) => {
      if (el.contains(e.target as Node)) return;
      onclose();
      // The click that follows must not reach whatever is underneath (e.g. play a pad).
      window.addEventListener('click', (c) => c.stopPropagation(), { capture: true, once: true });
    };
    window.addEventListener('pointerdown', outside, true);
    window.addEventListener('blur', onclose);
    window.addEventListener('resize', onclose);
    return () => {
      window.removeEventListener('pointerdown', outside, true);
      window.removeEventListener('blur', onclose);
      window.removeEventListener('resize', onclose);
    };
  });

  function onkeydown(e: KeyboardEvent) {
    e.stopPropagation();
    if (e.key === 'Escape') return onclose();
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    e.preventDefault();
    const btns = [...el.querySelectorAll<HTMLElement>('button:not(:disabled)')];
    const at = btns.indexOf(document.activeElement as HTMLElement);
    btns[(at + (e.key === 'ArrowDown' ? 1 : -1) + btns.length) % btns.length]?.focus();
  }
</script>

<div
  bind:this={el}
  class="menu"
  role="menu"
  tabindex="-1"
  style:left="{left}px"
  style:top="{top}px"
  {onkeydown}
  oncontextmenu={(e) => {
    e.preventDefault();
    e.stopPropagation();
  }}
>
  {#each items as item (item.label)}
    <button
      role="menuitem"
      class:danger={item.danger}
      disabled={item.disabled}
      onclick={() => {
        onclose();
        item.onselect();
      }}>{item.label}</button
    >
  {/each}
</div>

<style>
  .menu {
    position: fixed;
    z-index: 100;
    min-width: 168px;
    padding: 4px;
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border: 1px solid var(--line2);
    border-radius: var(--r-btn);
    box-shadow: 0 6px 18px rgba(0, 0, 0, 0.28);
  }
  button {
    height: 30px;
    padding: 0 10px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 12.5px;
    text-align: start;
    cursor: pointer;
  }
  button:hover:not(:disabled),
  button:focus-visible {
    background: var(--raised);
    outline: none;
  }
  button.danger {
    color: var(--red);
  }
  button:disabled {
    color: var(--ter);
    cursor: default;
  }
</style>
