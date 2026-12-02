<script lang="ts">
  import { refreshAudioDevices, selectAudioDevice, updateMasterVolume } from '../../lib/api';
  import { act } from '../../lib/act';
  import { openSettings } from '../../lib/dialogs';
  import { state as appState } from '../../lib/stores';
  import { formatDb } from '../../lib/taper';
  import VolumeSlider from '../VolumeSlider.svelte';
  import TopBarMenu from './TopBarMenu.svelte';

  let { anchor, onclose }: { anchor: HTMLElement; onclose: () => void } = $props();

  const devices = $derived($appState?.audioDevices ?? []);
  const system = $derived($appState?.settings.selectedAudioDeviceName == null);
  const engine = $derived($appState?.engine);
  const bad = $derived(engine && engine.status !== 'ready' ? engine : null);
  let shown = $state(0);
  const speaker = 'M4 9v6h4l5 4V5L8 9H4zM17 8.5a5 5 0 0 1 0 7';
</script>

{#snippet circ()}
  <span class="tm-circ">
    <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d={speaker} /></svg>
  </span>
{/snippet}

<TopBarMenu {anchor} label="Sound" {onclose}>
  {#snippet children(done)}
    <div class="tm-title">Sound</div>
    {#if bad}
      <div class="tm-status" class:red={bad.status === 'error'} class:amber={bad.status === 'starting'}>
        {bad.message ?? (bad.status === 'error' ? 'Engine error' : 'Engine starting…')}
      </div>
    {/if}
    <div class="tm-vol">
      <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d={speaker} /></svg>
      <VolumeSlider label="Master volume" value={$appState?.masterVolume ?? 0} onvolume={(v) => act(updateMasterVolume(v))} size="sm" menu bind:shown />
      <span class="tm-mono">{formatDb($appState?.masterVolume ?? 0)}</span>
    </div>
    <div class="tm-cap">Output</div>
    <button class="tm-row" role="menuitemradio" aria-checked={system} onclick={() => { done(true); act(selectAudioDevice(null)); }}>
      {@render circ()}<span class="lbl">System default</span>
    </button>
    {#each devices as d, i (`${d.name}#${i}`)}
      <button class="tm-row" role="menuitemradio" aria-checked={!system && d.isSelected} onclick={() => { done(true); act(selectAudioDevice(d.name)); }}>
        {@render circ()}<span class="lbl" dir="auto">{d.name}</span>
        <span class="tm-mono">{d.channels} ch</span>
        {#if d.isDefault}<span class="tm-tag">Default</span>{/if}
      </button>
    {/each}
    {#if devices.length === 0}<div class="tm-note">No output devices found</div>{/if}
    <button class="tm-row" role="menuitem" onclick={() => act(refreshAudioDevices())}><span class="lbl">Refresh</span></button>
    <div class="tm-sep" role="separator"></div>
    <button class="tm-row" role="menuitem" onclick={() => { done(false); openSettings('audio'); }}><span class="lbl">Audio settings…</span></button>
  {/snippet}
</TopBarMenu>
