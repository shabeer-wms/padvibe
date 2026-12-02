<script lang="ts">
  import '../components/dialogs/dialog.css';
  import { get } from 'svelte/store';
  import { deckCrossfader, playlistAdd, setSetting } from '../lib/api';
  import { act } from '../lib/act';
  import { dialogStack } from '../lib/dialogs';
  import { validDropExtension } from '../lib/dragdrop';
  import { throttleFrame } from '../lib/throttle';
  import { decks, onFileDrop, pushNotice } from '../lib/stores';
  import DialogHost from '../components/dialogs/DialogHost.svelte';
  import Toasts from '../components/Toasts.svelte';
  import Deck from './Deck.svelte';

  const k = $derived($decks);
  const autoNext = $derived(k?.autoNext ?? false);
  const fadeMs = $derived(k?.fadeMs ?? 0);

  let xf = $state<number | null>(null);
  const sendXf = throttleFrame((v: number) => act(deckCrossfader(v)));
  const xfShown = $derived(xf ?? Math.round((k?.crossfader ?? 0.5) * 100));

  // Native file drops (the shell's `file_drop`, CSS pixels) onto a deck's playlist append to it.
  $effect(() => {
    const un = onFileDrop(({ paths, x, y }) => {
      if (get(dialogStack).length > 0) return;
      const id = (document.elementFromPoint(x, y)?.closest('[data-playlist]') as HTMLElement | null)?.dataset.playlist;
      if (!id) return;
      const ok = paths.filter(validDropExtension);
      if (ok.length < paths.length) pushNotice(`Skipped ${paths.length - ok.length} unsupported file(s)`);
      if (ok.length) act(playlistAdd(Number(id), ok));
    });
    return () => void un.then((f) => f());
  });
</script>

<div class="win">
  <header>
    <span class="cap">DECKS</span>
    <div class="grow"></div>
    <div class="opt">
      <span class="d-label">Auto-next</span>
      <button class="d-switch" role="switch" aria-label="Auto-next" aria-checked={autoNext} onclick={() => act(setSetting('deckAutoNext', !autoNext))}></button>
    </div>
    <label class="opt">
      <span class="d-label">Crossfade</span>
      <input
        class="d-input num"
        type="number"
        min="0"
        max="10000"
        step="100"
        aria-label="Crossfade length (ms)"
        value={fadeMs}
        onchange={(e) => act(setSetting('deckFadeMs', Math.min(10000, Math.max(0, Math.round(Number(e.currentTarget.value) || 0)))))}
      />
      <span class="d-val">ms</span>
    </label>
  </header>

  <div class="decks" style:grid-template-columns="repeat({k?.decks.length ?? 2}, minmax(0, 1fr))">
    {#each k?.decks ?? [] as d (d.index)}
      <Deck deck={d} playlists={k?.playlists ?? []} />
    {/each}
  </div>

  <div class="xf">
    <span class="mono">1</span>
    <input
      class="d-range"
      type="range"
      min="0"
      max="100"
      aria-label="Crossfader"
      title="Double-click to centre"
      style:--p="{xfShown}%"
      value={xfShown}
      oninput={(e) => {
        xf = Number(e.currentTarget.value);
        sendXf(xf / 100);
      }}
      onchange={() => {
        sendXf.flush();
        xf = null;
      }}
      ondblclick={() => act(deckCrossfader(0.5))}
    />
    <span class="mono">2</span>
  </div>
  <DialogHost />
  <Toasts />
</div>

<style>
  .win {
    height: 100%;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  header {
    height: 52px;
    flex: none;
    box-sizing: border-box;
    display: flex;
    align-items: center;
    gap: 18px;
    padding: 0 16px;
    background: var(--surface);
    border-bottom: 1px solid var(--line);
  }
  .cap {
    font-size: 11px;
    font-weight: 650;
    letter-spacing: 0.7px;
    color: var(--sec);
  }
  .grow {
    flex: 1;
  }
  .opt {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .num {
    width: 84px;
    height: 28px;
    font-family: var(--font-mono);
    font-size: 12px;
  }
  .decks {
    flex: 1;
    min-height: 0;
    display: grid;
    gap: 12px;
    padding: 14px 16px 0;
    overflow: auto;
  }
  .xf {
    flex: none;
    display: flex;
    align-items: center;
    gap: 12px;
    width: min(420px, 80%);
    margin: 12px auto 16px;
  }
  .xf .d-range {
    flex: 1;
  }
  .mono {
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--sec);
  }
  @media (max-width: 760px) {
    .decks {
      grid-template-columns: 1fr !important;
    }
  }
</style>
