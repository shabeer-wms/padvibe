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
  const mac = /Mac/.test(navigator.platform);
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
  <div class="s-row">
    <div class="grow">
      <div class="title">Remaining time on pads</div>
      <div class="d-hint">Playing pads count down (-m:ss); amber from 10 s, red from 5 s.</div>
    </div>
    <button class="d-switch" role="switch" aria-label="Remaining time on pads" aria-checked={s?.padRemaining ?? true} onclick={() => act(setSetting('padRemaining', !(s?.padRemaining ?? true)))}></button>
  </div>
  <div class="s-row">
    <div class="grow">
      <div class="title">Global hotkeys</div>
      <div class="d-hint">
        Pad keys also work while PadVibe is in the background.
        {#if mac}macOS asks for the Accessibility (Input Monitoring) permission: allow PadVibe in System Settings → Privacy &amp; Security, then turn this on again.{/if}
        Keys the system refuses (taken by another app) are reported as a notice.
      </div>
    </div>
    <button class="d-switch" role="switch" aria-label="Global hotkeys" aria-checked={s?.globalHotkeys ?? false} onclick={() => act(setSetting('globalHotkeys', !(s?.globalHotkeys ?? false)))}></button>
  </div>
</div>
