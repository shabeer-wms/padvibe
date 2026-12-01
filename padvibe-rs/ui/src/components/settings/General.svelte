<script lang="ts">
  import { setSetting } from '../../lib/api';
  import { act } from '../../lib/act';
  import { state as appState } from '../../lib/stores';
  import type { SettingsView } from '../../lib/types';

  const THEMES: { id: SettingsView['themeMode']; label: string }[] = [
    { id: 'system', label: 'System' },
    { id: 'light', label: 'Light' },
    { id: 'dark', label: 'Dark' },
  ];
  const COLUMNS = [4, 5, 6, 8, 10];

  const s = $derived($appState?.settings);
</script>

<div class="s-card">
  <div class="s-row">
    <div class="grow">
      <div class="title">Theme</div>
      <div class="d-hint">System follows the operating system.</div>
    </div>
    <div class="d-seg" role="group" aria-label="Theme">
      {#each THEMES as t (t.id)}
        <button aria-pressed={s?.themeMode === t.id} onclick={() => act(setSetting('themeMode', t.id))}>{t.label}</button>
      {/each}
    </div>
  </div>
  <div class="s-row">
    <div class="grow">
      <div class="title">Grid columns</div>
      <div class="d-hint">The most pads per row. Narrow windows show fewer.</div>
    </div>
    <div class="d-chips" role="group" aria-label="Grid columns">
      {#each COLUMNS as n (n)}
        <button class="d-chip num" aria-pressed={s?.gridColumns === n} onclick={() => act(setSetting('gridColumns', n))}>{n}</button>
      {/each}
    </div>
  </div>
</div>
