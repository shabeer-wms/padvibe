<script lang="ts">
  // Where and how the Program mix is recorded; Record itself is in the window's header.
  import { setSetting } from '../lib/api';
  import { act } from '../lib/act';
  import { pickFolder } from '../lib/dialogs';
  import type { RecordView } from '../lib/types';

  const BITRATES = [96, 128, 160, 192, 256, 320];
  let { record }: { record: RecordView } = $props();

  async function choose() {
    const dir = await pickFolder();
    if (dir) await setSetting('recordDir', dir);
  }
</script>

<div class="cap">RECORDING</div>
<div class="row">
  <span class="path" dir="auto">{record.dir}</span>
  <button class="d-btn small" onclick={() => act(choose())}>Choose folder</button>
</div>
<div class="row">
  <div class="d-seg small" role="group" aria-label="Recording format">
    <button aria-pressed={record.format === 'mp3'} onclick={() => act(setSetting('recordFormat', 'mp3'))}>MP3</button>
    <button aria-pressed={record.format === 'wav'} onclick={() => act(setSetting('recordFormat', 'wav'))}>WAV</button>
  </div>
  {#if record.format === 'mp3'}
    <select class="d-input" aria-label="MP3 bitrate" value={record.bitrate} onchange={(e) => act(setSetting('recordBitrate', e.currentTarget.value))}>
      {#each BITRATES as k (k)}<option value={k}>{k} kbps</option>{/each}
    </select>
  {:else}
    <span class="d-note">16-bit</span>
  {/if}
</div>
{#if record.error}<div class="d-note" role="alert">{record.error}</div>{/if}
{#if record.file}<div class="d-note path" dir="auto">{record.recording ? 'Writing' : 'Last file'}: {record.file}</div>{/if}
<div class="d-note">Records what goes to air, live or not. Changes apply to the next recording.</div>

<style>
  .cap {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.7px;
    color: var(--sec);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .path {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  select {
    width: auto;
    height: 30px;
    font-size: 12px;
  }
</style>
