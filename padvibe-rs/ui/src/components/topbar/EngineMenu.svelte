<script lang="ts">
  import { restartEngine } from '../../lib/api';
  import { act } from '../../lib/act';
  import { openSettings } from '../../lib/dialogs';
  import { engineStatus, state as appState } from '../../lib/stores';
  import TopBarMenu from './TopBarMenu.svelte';

  let { anchor, onclose }: { anchor: HTMLElement; onclose: () => void } = $props();
  // Only the browser demo defines this hook: there is no audio engine behind it.
  const demo = '__padvibeDemo' in window;
  const engine = $derived($engineStatus);
  const text = $derived(
    demo ? 'Demo · sample data' : engine?.status === 'ready' ? 'Ready' : engine?.status === 'error' ? 'Error' : 'Starting',
  );
  const device = $derived(engine?.deviceName ?? $appState?.settings.selectedAudioDeviceName ?? 'Default output');
</script>

<TopBarMenu {anchor} label="Engine" {onclose}>
  {#snippet children(done)}
    <div class="tm-title">Engine</div>
    <div class="tm-info"><span>Status</span><span class="tm-val">{text}</span></div>
    {#if demo}
      <div class="tm-note">No audio engine: sample data only</div>
    {:else if engine?.status === 'error' && engine.message}
      <div class="tm-status red">{engine.message}</div>
    {/if}
    <div class="tm-info"><span>Output</span><span class="tm-val" dir="auto">{device}</span></div>
    {#if engine?.sampleRate}<div class="tm-info"><span>Sample rate</span><span class="tm-val">{engine.sampleRate / 1000} kHz</span></div>{/if}
    {#if $appState?.settings.bufferFrames}<div class="tm-info"><span>Buffer</span><span class="tm-val">{$appState.settings.bufferFrames} frames</span></div>{/if}
    <div class="tm-sep" role="separator"></div>
    <button class="tm-row" role="menuitem" disabled={demo} onclick={() => { done(true); act(restartEngine()); }}><span class="lbl">Restart engine</span></button>
    <button class="tm-row" role="menuitem" onclick={() => { done(false); openSettings('diagnostics'); }}><span class="lbl">Open diagnostics…</span></button>
  {/snippet}
</TopBarMenu>
