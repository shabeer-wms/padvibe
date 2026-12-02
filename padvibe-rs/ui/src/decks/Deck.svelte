<script lang="ts">
  import {
    deckCue, deckLoad, deckPause, deckPlay, deckRouting, deckSeek, deckSetPlaylist, deckVolume, playlistCreate,
    playlistMove, playlistRemove,
  } from '../lib/api';
  import { act } from '../lib/act';
  import { pickAudioFile, prompt } from '../lib/dialogs';
  import { formatTime } from '../lib/format';
  import { decks, peaks, pushNotice } from '../lib/stores';
  import type { DeckView, PlaylistView } from '../lib/types';
  import ChannelStrip from '../components/ChannelStrip.svelte';

  let { deck, playlists }: { deck: DeckView; playlists: PlaylistView[] } = $props();

  const n = $derived(deck.index + 1);
  // svelte-ignore state_referenced_locally
  const feed = peaks(decks, ($k) => $k?.decks[deck.index]?.level);
  const playlist = $derived(playlists.find((p) => p.id === deck.playlistId));

  let scrub = $state<number | null>(null);
  const progress = $derived(deck.durationS > 0 ? Math.min(1, deck.positionS / deck.durationS) : 0);
  const pos = $derived(scrub ?? Math.round(progress * 1000));

  async function loadFile() {
    try {
      const path = await pickAudioFile();
      if (path) act(deckLoad(deck.index, path));
    } catch (e) {
      pushNotice(String((e as Error)?.message ?? e));
    }
  }
  async function pickPlaylist(v: string) {
    if (v !== 'new') return act(deckSetPlaylist(deck.index, v === '' ? null : Number(v)));
    const name = (await prompt('New playlist', '', 'Create'))?.trim();
    if (name) act(playlistCreate(name).then((id) => deckSetPlaylist(deck.index, id)));
  }

  // Reorder by dragging a row onto another (HTML drag and drop inside the list).
  let dragFrom = $state<number | null>(null);
  let dragOver = $state<number | null>(null);
  function drop(to: number) {
    if (playlist && dragFrom !== null && dragFrom !== to) act(playlistMove(playlist.id, dragFrom, to));
    dragFrom = dragOver = null;
  }
</script>

<section class="deck" data-deck={deck.index} class:playing={deck.playing} aria-label="Deck {n}">
  <div class="head">
    <span class="num">DECK {n}</span>
    <span class="title" dir="auto" data-testid="deck-title">{deck.title || 'No track'}</span>
    <span class="time mono" aria-label="Deck {n} position">{formatTime(deck.positionS)}</span>
    <span class="time mono rem">−{formatTime(Math.max(0, deck.durationS - deck.positionS))}</span>
  </div>

  <div class="main">
    <div class="ctl">
      <input
        class="d-range seek"
        type="range"
        min="0"
        max="1000"
        aria-label="Deck {n} seek"
        disabled={!deck.path}
        style:--p="{pos / 10}%"
        value={pos}
        oninput={(e) => (scrub = Number(e.currentTarget.value))}
        onchange={(e) => {
          act(deckSeek(deck.index, (Number(e.currentTarget.value) / 1000) * deck.durationS));
          scrub = null;
        }}
      />
      {#if deck.cueS != null && deck.durationS > 0}
        <div class="cuemark" style:left="{(deck.cueS / deck.durationS) * 100}%" title="Cue point {formatTime(deck.cueS)}"></div>
      {/if}

      <div class="transport">
        <button class="d-btn cue" disabled={!deck.path} title="Playing: back to the cue point. Paused: set the cue point here" onclick={() => act(deckCue(deck.index))}>Cue</button>
        <button
          class="d-btn play"
          aria-label={deck.playing ? `Pause deck ${n}` : `Play deck ${n}`}
          disabled={!deck.path}
          onclick={() => act(deck.playing ? deckPause(deck.index) : deckPlay(deck.index))}
        >
          {#if deck.playing}
            <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="6" y="5" width="4" height="14" rx="1" /><rect x="14" y="5" width="4" height="14" rx="1" /></svg>
          {:else}
            <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M7 5l12 7-12 7z" /></svg>
          {/if}
        </button>
        <button class="d-btn" onclick={loadFile}>Load file…</button>
      </div>

      <div class="routing">
        <button class="tog air" aria-pressed={deck.toProgram} onclick={() => act(deckRouting(deck.index, !deck.toProgram, deck.toCue))}>To air</button>
        <button class="tog" aria-pressed={deck.toCue} title="Hear it on the cue (headphone) output" onclick={() => act(deckRouting(deck.index, deck.toProgram, !deck.toCue))}>Cue</button>
      </div>
    </div>
    <ChannelStrip name="Deck {n}" volume={deck.volume} meters={[{ channel: 'l' }, { channel: 'r' }]} {feed} onvolume={(v) => act(deckVolume(deck.index, v))} />
  </div>

  <div class="pl" data-playlist={playlist?.id}>
    <div class="plhead">
      <select class="d-input" aria-label="Deck {n} playlist" value={deck.playlistId == null ? '' : String(deck.playlistId)} onchange={(e) => pickPlaylist(e.currentTarget.value)}>
        <option value="">No playlist</option>
        {#each playlists as p (p.id)}<option value={String(p.id)}>{p.name}</option>{/each}
        <option value="new">New playlist…</option>
      </select>
    </div>
    {#if playlist}
      <ol class="items" aria-label="Playlist {playlist.name}">
        {#each playlist.items as it, k (it.id)}
          <li
            class="item"
            class:current={it.path === deck.path}
            class:over={dragOver === k && dragFrom !== k}
            draggable="true"
            ondragstart={(e) => {
              dragFrom = k;
              e.dataTransfer?.setData('text/plain', String(k));
            }}
            ondragover={(e) => {
              e.preventDefault();
              dragOver = k;
            }}
            ondragend={() => (dragFrom = dragOver = null)}
            ondrop={(e) => {
              e.preventDefault();
              drop(k);
            }}
            ondblclick={() => act(deckLoad(deck.index, it.path))}
          >
            <span class="pos mono">{k + 1}</span>
            <span class="t" dir="auto">{it.title}</span>
            <button class="mini" aria-label="Load {it.title}" onclick={() => act(deckLoad(deck.index, it.path))}>Load</button>
            <button class="mini" aria-label="Remove {it.title}" onclick={() => act(playlistRemove(playlist.id, it.id))}>×</button>
          </li>
        {:else}
          <li class="empty">Drop audio files here</li>
        {/each}
      </ol>
    {:else}
      <div class="empty">Pick or create a playlist to queue tracks.</div>
    {/if}
  </div>
</section>

<style>
  .deck {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 14px;
    border: 1px solid var(--line);
    border-radius: var(--r-tile);
    background: var(--surface);
  }
  .deck.playing {
    border-color: color-mix(in srgb, var(--green) 50%, var(--line));
  }
  .head {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }
  .num {
    font-size: 11px;
    font-weight: 650;
    letter-spacing: 0.7px;
    color: var(--sec);
  }
  .title {
    flex: 1;
    min-width: 0;
    font-size: 15px;
    font-weight: 650;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .mono {
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
  }
  .time {
    font-size: 12px;
  }
  .rem {
    color: var(--sec);
  }
  .main {
    display: flex;
    gap: 12px;
  }
  .ctl {
    position: relative;
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .seek {
    width: 100%;
  }
  .cuemark {
    position: absolute;
    top: -3px;
    width: 2px;
    height: 12px;
    margin-left: -1px;
    background: var(--amber);
    pointer-events: none;
  }
  .transport,
  .routing {
    display: flex;
    gap: 6px;
  }
  .play {
    width: 48px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .playing .play {
    border-color: var(--green);
    color: var(--green);
  }
  .cue {
    color: var(--amber);
  }
  .tog {
    height: 28px;
    padding: 0 12px;
    border: 1px solid var(--line2);
    border-radius: 6px;
    background: transparent;
    color: var(--sec);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  .tog[aria-pressed='true'] {
    border-color: var(--accent);
    color: var(--accent);
  }
  .tog.air[aria-pressed='true'] {
    border-color: var(--red);
    color: var(--red);
  }
  .pl {
    flex: 1;
    min-height: 120px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .plhead .d-input {
    height: 30px;
    font-size: 12.5px;
  }
  .items {
    flex: 1;
    margin: 0;
    padding: 4px;
    list-style: none;
    overflow-y: auto;
    border: 1px solid var(--line);
    border-radius: var(--r-btn);
  }
  .item {
    min-height: 30px;
    padding: 0 6px;
    display: flex;
    align-items: center;
    gap: 8px;
    border-radius: 6px;
    cursor: grab;
  }
  .item:hover {
    background: var(--raised);
  }
  .item.current {
    color: var(--green);
    font-weight: 600;
  }
  .item.over {
    box-shadow: inset 0 2px 0 var(--accent);
  }
  .pos {
    width: 20px;
    font-size: 11px;
    color: var(--ter);
  }
  .t {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .mini {
    height: 22px;
    padding: 0 6px;
    border: 1px solid var(--line2);
    border-radius: 5px;
    background: transparent;
    color: var(--sec);
    font: inherit;
    font-size: 11px;
    cursor: pointer;
    opacity: 0;
  }
  .item:hover .mini,
  .mini:focus-visible {
    opacity: 1;
  }
  .empty {
    padding: 14px;
    font-size: 12px;
    color: var(--ter);
    text-align: center;
  }
</style>
