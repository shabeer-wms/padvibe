<script lang="ts">
  import { act } from '../lib/act';
  import { broadcastLogClear } from '../lib/api';
  import { copyText } from '../lib/clipboard';
  import { formatClock } from '../lib/format';
  import type { BroadcastLogEntry } from '../lib/types';

  let { entries }: { entries: BroadcastLogEntry[] } = $props();

  const FILTERS = [
    { id: 'all', label: 'All' },
    { id: 'warn', label: 'Warnings' },
    { id: 'error', label: 'Errors' },
  ] as const;
  let filter = $state<'all' | 'warn' | 'error'>('all');
  let query = $state('');
  // follows the newest line until the user scrolls up
  let stick = $state(true);
  let box: HTMLOListElement;

  const shown = $derived.by(() => {
    const q = query.trim().toLowerCase();
    return entries.filter(
      (e) =>
        (filter === 'all' || e.level === 'error' || (filter === 'warn' && e.level === 'warn')) &&
        (!q || e.msg.toLowerCase().includes(q)),
    );
  });
  const line = (e: BroadcastLogEntry) => `${formatClock(e.t)} ${e.level.toUpperCase().padEnd(5)} ${e.msg}`;

  // Re-pin only when a line is added or removed: every event is a fresh array, and pinning on
  // each would undo a scroll-up before its scroll event arrives.
  const tail = $derived(`${shown.length}:${shown.at(-1)?.t}:${shown.at(-1)?.msg}`);
  $effect(() => {
    void tail;
    if (stick && box) box.scrollTop = box.scrollHeight;
  });
  function jump() {
    stick = true;
    box.scrollTop = box.scrollHeight;
  }
</script>

<section class="log" aria-label="Event log">
  <div class="bar">
    <span class="cap">EVENT LOG</span>
    <div class="d-seg small" role="group" aria-label="Log filter">
      {#each FILTERS as f (f.id)}
        <button aria-pressed={filter === f.id} onclick={() => (filter = f.id)}>{f.label}</button>
      {/each}
    </div>
    <input class="d-input search" type="search" aria-label="Search log" placeholder="Search" bind:value={query} />
    <button class="d-btn small" disabled={!shown.length} onclick={() => copyText(shown.map(line).join('\n'))}>Copy log</button>
    <button class="d-btn small" disabled={!entries.length} onclick={() => act(broadcastLogClear())}>Clear</button>
  </div>
  <div class="wrap">
    <ol
      bind:this={box}
      tabindex="-1"
      onscroll={() => (stick = box.scrollTop + box.clientHeight >= box.scrollHeight - 4)}
    >
      {#each shown as e, i (i + ':' + e.t)}
        <li class={e.level}><time datetime={new Date(e.t).toISOString()}>{formatClock(e.t)}</time><span class="lvl">{e.level}</span><span class="msg" dir="auto">{e.msg}</span></li>
      {:else}
        <li class="empty">{entries.length ? 'No matching events' : 'No events yet'}</li>
      {/each}
    </ol>
    {#if !stick}
      <button class="d-btn small jump" onclick={jump}>Paused · Jump to latest</button>
    {/if}
  </div>
</section>

<style>
  .log {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }
  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }
  .cap {
    flex: 1;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.7px;
    color: var(--sec);
  }
  .d-seg.small {
    margin: 0;
  }
  .search {
    width: 150px;
    height: 28px;
    font-size: 12px;
  }
  .wrap {
    position: relative;
  }
  ol {
    height: 180px;
    margin: 0;
    padding: 6px 0;
    list-style: none;
    overflow-y: auto;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--raised);
    font-family: var(--font-mono);
    font-size: 11.5px;
    line-height: 1.6;
  }
  li {
    display: flex;
    gap: 10px;
    padding: 0 10px;
  }
  time {
    color: var(--ter);
    flex: none;
  }
  .lvl {
    flex: none;
    width: 40px;
    text-transform: uppercase;
    font-size: 10px;
    font-weight: 700;
    line-height: 18px;
    color: var(--sec);
  }
  .msg {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .warn .lvl,
  .warn .msg {
    color: var(--amber);
  }
  .error .lvl,
  .error .msg {
    color: var(--timer-crit);
  }
  .empty {
    color: var(--ter);
  }
  .jump {
    position: absolute;
    right: 10px;
    bottom: 8px;
  }
</style>
