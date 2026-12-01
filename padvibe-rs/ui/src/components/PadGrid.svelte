<script lang="ts">
  import { get } from 'svelte/store';
  import { assignFile } from '../lib/api';
  import { act } from '../lib/act';
  import { dialogStack } from '../lib/dialogs';
  import { tileIndexAt, validDropExtension } from '../lib/dragdrop';
  import { gridColumns } from '../lib/format';
  import { onFileDrop, pushNotice, state as appState, transport } from '../lib/stores';
  import type { PadView } from '../lib/types';
  import PadTile from './PadTile.svelte';

  let width = $state(0);

  const bank = $derived($appState?.banks[$appState.activeBank]);
  const cols = $derived(gridColumns(width, $appState?.settings.gridColumns ?? 5));
  // `transport.pads` is index-aligned with the active bank and fresher than the snapshot.
  const pads = $derived(
    (bank?.pads ?? []).map((p, i): { pad: PadView; i: number } => {
      const live = $transport?.pads.length === bank?.pads.length ? $transport?.pads[i] : undefined;
      return { pad: live ? { ...p, ...live } : p, i };
    }),
  );
  const sections = $derived([
    { id: 'foreground', label: 'FOREGROUND', items: pads.filter((x) => !x.pad.isBackground) },
    { id: 'background', label: 'BACKGROUND', items: pads.filter((x) => x.pad.isBackground) },
  ].filter((s) => s.id === 'foreground' || s.items.length > 0));

  // Native file drops carry a pointer position (CSS pixels); assign the first file to the tile under it.
  $effect(() => {
    const un = onFileDrop(({ paths, x, y }) => {
      const path = paths[0];
      if (!path || get(dialogStack).length > 0) return;
      const tiles = [...document.querySelectorAll<HTMLElement>('[data-pad]')];
      const hit = tileIndexAt(x, y, tiles.map((t) => t.getBoundingClientRect()));
      if (hit === null) return;
      if (!validDropExtension(path)) return pushNotice(`Unsupported file type: ${path.split(/[\\/]/).pop()}`);
      act(assignFile(Number(tiles[hit].dataset.pad), path));
    });
    return () => void un.then((f) => f());
  });
</script>

<div class="grid-root" bind:clientWidth={width}>
  {#each sections as s (s.id)}
    <section data-section={s.id}>
      <div class="head">
        <span class="label">{s.label}</span>
        <span class="count">{s.items.filter((x) => x.pad.state !== 'empty').length} / {s.items.length}</span>
        {#if s.id === 'background'}<span class="note">excluded from the API and the master timer</span>{/if}
      </div>
      <div class="grid" style:grid-template-columns="repeat({cols}, minmax(0, 1fr))">
        {#each s.items as x (x.i)}
          <PadTile pad={x.pad} index={x.i} />
        {/each}
      </div>
    </section>
  {/each}
</div>

<style>
  .grid-root {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  section {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .head {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  .label {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.7px;
    color: var(--sec);
  }
  .count {
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--ter);
  }
  .note {
    font-size: 11px;
    color: var(--ter);
  }
  .grid {
    display: grid;
    gap: 10px;
  }
</style>
