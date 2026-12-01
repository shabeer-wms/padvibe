<script lang="ts">
  import { addBank, deleteBank, renameBank, switchTab } from '../lib/api';
  import { act } from '../lib/act';
  import { confirm, prompt } from '../lib/dialogs';
  import { state as appState } from '../lib/stores';
  import ContextMenu from './ContextMenu.svelte';

  let menu = $state<{ x: number; y: number; i: number } | null>(null);

  const banks = $derived($appState?.banks ?? []);
  const active = $derived($appState?.activeBank ?? 0);

  async function add() {
    const name = (await prompt('New bank', '', 'Add'))?.trim();
    if (name) act(addBank(name));
  }
  async function rename(i: number) {
    const name = (await prompt('Rename bank', banks[i].name))?.trim();
    if (name && name !== banks[i].name) act(renameBank(i, name));
  }
  async function remove(i: number) {
    if (await confirm('Delete bank', `Delete "${banks[i].name}" and all its pads?`)) act(deleteBank(i));
  }

  // Built with the index as a plain number: the menu closes (menu = null) before an item runs.
  const menuItems = (i: number) => [
    { label: 'Rename', onselect: () => rename(i) },
    { label: 'Delete', onselect: () => remove(i), danger: true, disabled: banks.length <= 1 },
  ];
</script>

<div class="tabs" role="tablist" aria-label="Banks">
  {#each banks as b, i (b.id)}
    <button
      role="tab"
      dir="auto"
      class:on={i === active}
      aria-selected={i === active}
      onclick={() => i !== active && act(switchTab(i))}
      ondblclick={() => rename(i)}
      oncontextmenu={(e) => {
        e.preventDefault();
        menu = { x: e.clientX, y: e.clientY, i };
      }}>{b.name}</button
    >
  {/each}
  <button class="plus" aria-label="Add bank" onclick={add}>
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14" /></svg>
  </button>
</div>

{#if menu}
  <ContextMenu x={menu.x} y={menu.y} onclose={() => (menu = null)} items={menuItems(menu.i)} />
{/if}

<style>
  .tabs {
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 3px;
    border-radius: 9px;
    background: var(--raised);
    min-width: 0;
    overflow-x: auto;
    scrollbar-width: none;
  }
  button {
    flex: none;
    height: 28px;
    padding: 0 14px;
    border-radius: 7px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--sec);
    font: inherit;
    font-size: 12.5px;
    font-weight: 500;
    line-height: 1.5;
    white-space: nowrap;
    cursor: pointer;
  }
  button.on {
    background: var(--seg-on);
    border-color: var(--line2);
    color: var(--text);
    font-weight: 600;
  }
  .plus {
    width: 28px;
    padding: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    border: 0;
  }
  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
</style>
