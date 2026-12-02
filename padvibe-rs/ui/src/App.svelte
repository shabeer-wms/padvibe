<script lang="ts">
  import BottomBar from './components/BottomBar.svelte';
  import DialogHost from './components/dialogs/DialogHost.svelte';
  import Mixer from './components/Mixer.svelte';
  import PadGrid from './components/PadGrid.svelte';
  import Splash from './components/Splash.svelte';
  import Toasts from './components/Toasts.svelte';
  import TopBar from './components/TopBar.svelte';
  import { listen } from '@tauri-apps/api/event';
  import {
    addPad, assignFile, panicStop, playPad, stopAll, triggerPadRestart, triggerRelease,
  } from './lib/api';
  import { act } from './lib/act';
  import { dialog, dialogHost, pickAudioFile } from './lib/dialogs';
  import { handleKey, handleKeyUp, isTypingTarget } from './lib/keyboard';
  import { pushNotice, state as appState } from './lib/stores';

  let mixerOpen = $state(false);

  // The splash covers start-up only: once the engine has been ready, a later restart or device
  // change shows in the status chip instead of replacing the window. A startup error always blocks.
  let booted = $state(false);
  $effect(() => {
    if ($appState?.engine.status === 'ready') booted = true;
  });
  const splash = $derived(!!$appState?.startupError || !booted);

  const isEditing = (e: KeyboardEvent) =>
    isTypingTarget(e.target as HTMLElement | null) || (dialogHost.mounted && $dialog !== null);
  const bankPads = () => $appState?.banks[$appState.activeBank]?.pads ?? [];

  /** "Import audio…" from the app menu: into the first empty foreground pad, else a new pad. */
  async function importAudio() {
    try {
      const path = await pickAudioFile();
      if (!path) return;
      const pads = bankPads();
      const free = pads.findIndex((p) => p.state === 'empty' && !p.isBackground && p.kind !== 'stopAll');
      act(free >= 0 ? assignFile(free, path) : addPad(false).then(() => assignFile(pads.length, path)));
    } catch (e) {
      pushNotice(String((e as Error)?.message ?? e));
    }
  }

  // The native app menu sends these ids; the shell handles its other items (timer, banks, help).
  const MENU: Record<string, () => void> = {
    add_pad: () => act(addPad(false)),
    add_background_pad: () => act(addPad(true)),
    import_audio: importAudio,
    toggle_mixer: () => (mixerOpen = !mixerOpen),
  };
  $effect(() => {
    const un = listen<string>('menu', (e) => !splash && MENU[e.payload]?.());
    return () => void un.then((f) => f());
  });

  function onkeyup(e: KeyboardEvent) {
    if (splash) return;
    const i = handleKeyUp(e, { editing: isEditing(e), pads: bankPads() });
    if (i !== null) act(triggerRelease(i));
  }

  function onkeydown(e: KeyboardEvent) {
    if (splash) return; // start-up and fatal-error screens are blocking: no pad keys or Space
    const editing = isEditing(e);
    if (e.key === 'Escape' && mixerOpen && !editing) {
      mixerOpen = false; // the drawer only exists below 900 px; above it the flag is inert
      return;
    }
    const a = handleKey(e, { editing, pads: bankPads() });
    if (!a) return;
    e.preventDefault();
    if (a.type === 'stopAll') act(stopAll());
    else if (a.type === 'panic') act(panicStop());
    else act((a.type === 'play' ? playPad : triggerPadRestart)(a.i));
  }
</script>

<svelte:window {onkeydown} {onkeyup} />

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
