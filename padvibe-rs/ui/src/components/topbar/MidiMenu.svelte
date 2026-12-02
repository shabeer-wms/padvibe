<script lang="ts">
  import { midiConnect, midiDisconnect, refreshMidiDevices } from '../../lib/api';
  import { act } from '../../lib/act';
  import { openSettings } from '../../lib/dialogs';
  import { state as appState } from '../../lib/stores';
  import TopBarMenu from './TopBarMenu.svelte';

  let { anchor, onclose }: { anchor: HTMLElement; onclose: () => void } = $props();
  const devices = $derived($appState?.midiDevices ?? []);
</script>

<TopBarMenu {anchor} label="MIDI input" {onclose}>
  {#snippet children(done)}
    <div class="tm-title">MIDI input</div>
    {#if $appState?.learning}<div class="tm-note">Learning: press a control on your device</div>{/if}
    {#each devices as d, i (`${d.name}#${i}`)}
      <button class="tm-row" role="menuitemradio" aria-checked={d.connected} onclick={() => { done(true); act(d.connected ? midiDisconnect() : midiConnect(d.name)); }}>
        <span class="tm-mark">
          {#if d.connected}<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12.5l4.5 4.5L19 7.5" /></svg>{/if}
        </span>
        <span class="lbl" dir="auto">{d.name}</span>
      </button>
    {/each}
    {#if devices.length === 0}<div class="tm-note">No MIDI devices found</div>{/if}
    <button class="tm-row" role="menuitem" onclick={() => act(refreshMidiDevices())}><span class="lbl">Refresh</span></button>
    <div class="tm-sep" role="separator"></div>
    <button class="tm-row" role="menuitem" onclick={() => { done(false); openSettings('midi'); }}><span class="lbl">MIDI settings…</span></button>
  {/snippet}
</TopBarMenu>
