<script lang="ts">
  import { midiConnect, midiDisconnect, refreshMidiDevices } from '../../lib/api';
  import { act } from '../../lib/act';
  import { state as appState } from '../../lib/stores';

  const devices = $derived($appState?.midiDevices ?? []);
</script>

<div class="s-group">
  <div class="s-cap">
    MIDI INPUT
    <button class="d-btn small" onclick={() => act(refreshMidiDevices())}>Refresh</button>
  </div>
  {#if devices.length === 0}
    <div class="s-card s-empty">No MIDI devices found. Plug one in and press Refresh.</div>
  {:else}
    <div class="s-card">
      {#each devices as d, i (`${d.name}#${i}`)}
        <div class="s-row tight">
          <span class="s-dot" class:off={!d.connected}></span>
          <span class="grow" dir="auto">{d.name}</span>
          <span class="s-mono">{d.connected ? 'connected' : 'not connected'}</span>
          {#if d.connected}
            <button class="d-btn small" onclick={() => act(midiDisconnect())}>Disconnect</button>
          {:else}
            <button class="d-btn small" onclick={() => act(midiConnect(d.name))}>Connect</button>
          {/if}
        </div>
      {/each}
    </div>
  {/if}
</div>
