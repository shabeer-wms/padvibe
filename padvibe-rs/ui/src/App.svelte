<script lang="ts">
  import BottomBar from './components/BottomBar.svelte';
  import DialogHost from './components/dialogs/DialogHost.svelte';
  import Mixer from './components/Mixer.svelte';
  import PadGrid from './components/PadGrid.svelte';
  import Splash from './components/Splash.svelte';
  import Toasts from './components/Toasts.svelte';
  import TopBar from './components/TopBar.svelte';
  import { playPad, stopAll, stopPad } from './lib/api';
  import { act } from './lib/act';
  import { dialog, dialogHost } from './lib/dialogs';
  import { handleKey, isTypingTarget } from './lib/keyboard';
  import { state as appState } from './lib/stores';

  let mixerOpen = $state(false);

  // The splash covers start-up only: once the engine has been ready, a later restart or device
  // change shows in the status chip instead of replacing the window. A startup error always blocks.
  let booted = $state(false);
  $effect(() => {
    if ($appState?.engine.status === 'ready') booted = true;
  });
  const splash = $derived(!!$appState?.startupError || !booted);

  function onkeydown(e: KeyboardEvent) {
    if (splash) return; // start-up and fatal-error screens are blocking: no pad keys or Space
    const t = e.target as HTMLElement | null;
    const editing = isTypingTarget(t) || (dialogHost.mounted && $dialog !== null);
    if (e.key === 'Escape' && mixerOpen && !editing) {
      mixerOpen = false; // the drawer only exists below 900 px; above it the flag is inert
      return;
    }
    const pads = $appState?.banks[$appState.activeBank]?.pads ?? [];
    const a = handleKey(e, { editing, pads });
    if (!a) return;
    e.preventDefault();
    if (a.type === 'stopAll') act(stopAll());
    else act((a.type === 'play' ? playPad : stopPad)(a.i));
  }
</script>

<svelte:window {onkeydown} />

<div class="app">
  {#if splash}
    <Splash oncontinue={() => (booted = true)} />
  {:else}
    <TopBar {mixerOpen} ontogglemixer={() => (mixerOpen = !mixerOpen)} />
    <div class="body">
      <main><PadGrid /></main>
      {#if mixerOpen}<button class="backdrop" aria-label="Close mixer" onclick={() => (mixerOpen = false)}></button>{/if}
      <Mixer open={mixerOpen} />
    </div>
    <BottomBar />
  {/if}
  <DialogHost />
  <Toasts />
</div>

<style>
  .app {
    height: 100%;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .body {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
  }
  main {
    flex: 1;
    min-width: 0;
    overflow-y: auto;
    box-sizing: border-box;
    padding: 16px 16px 12px;
  }
  .backdrop {
    display: none;
  }
  @media (max-width: 899px) {
    .backdrop {
      display: block;
      position: absolute;
      inset: 0;
      z-index: 10;
      border: 0;
      background: color-mix(in srgb, var(--bg) 60%, transparent);
    }
  }
</style>
