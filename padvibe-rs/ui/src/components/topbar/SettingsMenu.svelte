<script lang="ts">
  import { setSetting } from '../../lib/api';
  import { act } from '../../lib/act';
  import { openSettings } from '../../lib/dialogs';
  import { state as appState } from '../../lib/stores';
  import TopBarMenu from './TopBarMenu.svelte';

  let { anchor, onclose }: { anchor: HTMLElement; onclose: () => void } = $props();
  const themes = [['system', 'System'], ['light', 'Light'], ['dark', 'Dark']] as const;
  const columns = [4, 5, 6, 8, 10];
  const mode = $derived($appState?.settings.themeMode);
  const cols = $derived($appState?.settings.gridColumns);
</script>

<TopBarMenu {anchor} label="Settings" {onclose}>
  {#snippet children(done)}
    <div class="tm-cap">Theme</div>
    {#each themes as [v, name] (v)}
      <button class="tm-row" role="menuitemradio" aria-checked={mode === v} onclick={() => { done(true); act(setSetting('themeMode', v)); }}>
        <span class="tm-mark">
          {#if mode === v}<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12.5l4.5 4.5L19 7.5" /></svg>{/if}
        </span>
        <span class="lbl">{name}</span>
      </button>
    {/each}
    <div class="tm-cap">Grid columns</div>
    <div class="tm-seg" role="group" aria-label="Grid columns">
      {#each columns as n (n)}
        <button role="menuitemradio" aria-checked={cols === n} data-cols={n} onclick={() => { done(true); act(setSetting('gridColumns', n)); }}>{n}</button>
      {/each}
    </div>
    <div class="tm-sep" role="separator"></div>
    <button class="tm-row" role="menuitem" onclick={() => { done(false); openSettings('general'); }}><span class="lbl">All settings…</span></button>
    <button class="tm-row" role="menuitem" onclick={() => { done(false); openSettings('diagnostics'); }}><span class="lbl">Diagnostics…</span></button>
  {/snippet}
</TopBarMenu>
