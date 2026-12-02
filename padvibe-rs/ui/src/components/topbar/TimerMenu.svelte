<script lang="ts">
  import { openTimerWindow } from '../../lib/api';
  import { act } from '../../lib/act';
  import { copyText } from '../../lib/clipboard';
  import { state as appState, transport } from '../../lib/stores';
  import TopBarMenu from './TopBarMenu.svelte';

  let { anchor, onclose }: { anchor: HTMLElement; onclose: () => void } = $props();
  const ip = $derived($appState?.localIp ?? null);
</script>

<TopBarMenu {anchor} label="Timer" {onclose}>
  {#snippet children(done)}
    <div class="tm-title">Timer</div>
    <div class="tm-info"><span>Remaining</span><span class="tm-mono">{$transport?.formattedRemaining ?? '00:00'}</span></div>
    <button class="tm-row" role="menuitem" onclick={() => { done(true); act(openTimerWindow()); }}><span class="lbl">Open timer window</span></button>
    <button class="tm-row" role="menuitem" disabled={ip === null} onclick={() => { done(true); void copyText(`http://${ip}:9696/overlay/timer`); }}>
      <span class="lbl">Copy OBS overlay URL</span>
      {#if ip === null}<span class="tm-mono">No network address</span>{/if}
    </button>
  {/snippet}
</TopBarMenu>
