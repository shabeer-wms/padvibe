<script lang="ts">
  import { openTimerWindow } from '../lib/api';
  import { act } from '../lib/act';
  import { openSettings } from '../lib/dialogs';
  import { engineStatus, state as appState } from '../lib/stores';
  import BankTabs from './BankTabs.svelte';

  let { ontogglemixer, mixerOpen = false }: { ontogglemixer: () => void; mixerOpen?: boolean } = $props();

  // Only the browser demo defines this hook: there is no audio engine behind it, so say so.
  const demo = '__padvibeDemo' in window;
  const engine = $derived($engineStatus);
  const ui = $derived(
    demo
      ? { cls: 'amber', text: 'Demo · sample data' }
      : engine?.status === 'error'
        ? { cls: 'red', text: 'Engine error' }
        : engine?.status === 'ready'
          ? { cls: 'green', text: 'Engine ready' }
          : { cls: 'amber', text: 'Engine starting…' },
  );
  const device = $derived(
    engine?.deviceName ?? $appState?.settings.selectedAudioDeviceName ?? 'Default output',
  );
  const rate = $derived(engine?.sampleRate ? `${engine.sampleRate / 1000} kHz` : '');
  const midi = $derived($appState?.settings.midiDeviceName ?? 'No MIDI');
</script>

<header>
  <div class="brand">
    <svg width="24" height="24" viewBox="0 0 24 24" aria-hidden="true"><rect width="24" height="24" rx="7" fill="var(--accent-solid)" /><rect x="5.5" y="5.5" width="5.5" height="5.5" rx="1.6" fill="white" /><rect x="13" y="5.5" width="5.5" height="5.5" rx="1.6" fill="white" opacity="0.5" /><rect x="5.5" y="13" width="5.5" height="5.5" rx="1.6" fill="white" opacity="0.5" /><rect x="13" y="13" width="5.5" height="5.5" rx="1.6" fill="white" /></svg>
    <span class="app-name">PadVibe</span>
  </div>
  <div class="sep"></div>
  <BankTabs />
  <div class="grow"></div>

  <button class="chip status {ui.cls}" title={demo ? 'No audio engine: sample data only' : (engine?.message ?? ui.text)} onclick={() => openSettings('diagnostics')}>
    <span class="dot"></span><span class="label">{ui.text}</span>
  </button>
  <button class="chip" aria-label="Audio output" title="{device} {rate}" onclick={() => openSettings('audio')}>
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 9v6h4l5 4V5L8 9H4zM17 8.5a5 5 0 0 1 0 7" /></svg>
    <span class="label">{device}</span>
    {#if rate}<span class="label mono">{rate}</span>{/if}
  </button>
  <button class="chip" aria-label="MIDI input" title={midi} onclick={() => openSettings('midi')}>
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="5" width="18" height="14" rx="3" /><path d="M7 15v-3M11 15v-5M15 15v-4M19 15v-2" /></svg>
    <span class="label">{midi}</span>
  </button>
  <button class="chip icon" aria-label="Open timer window" onclick={() => act(openTimerWindow())}>
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="13" r="8" /><path d="M12 9v4l2.5 2M9.5 2.5h5" /></svg>
  </button>
  <button class="chip icon" aria-label="Settings" onclick={() => openSettings('general')}>
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" aria-hidden="true"><path d="M4 7h9M17 7h3M4 17h3M11 17h9" /><circle cx="15" cy="7" r="2" /><circle cx="9" cy="17" r="2" /></svg>
  </button>
  <button class="chip icon drawer-toggle" aria-label="Toggle mixer" aria-expanded={mixerOpen} onclick={ontogglemixer}>
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" aria-hidden="true"><path d="M6 4v16M12 4v16M18 4v16" /><circle cx="6" cy="14" r="2" fill="var(--surface)" /><circle cx="12" cy="8" r="2" fill="var(--surface)" /><circle cx="18" cy="12" r="2" fill="var(--surface)" /></svg>
  </button>
</header>

<style>
  header {
    height: 52px;
    flex: none;
    box-sizing: border-box;
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 0 14px 0 16px;
    background: var(--surface);
    border-bottom: 1px solid var(--line);
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    flex: none;
  }
  .app-name {
    font-size: 15px;
    font-weight: 650;
    letter-spacing: -0.2px;
  }
  .sep {
    width: 1px;
    height: 20px;
    background: var(--line);
    flex: none;
  }
  .grow {
    flex: 1;
  }
  .chip {
    flex: none;
    height: 30px;
    padding: 0 10px;
    display: flex;
    align-items: center;
    gap: 8px;
    border-radius: var(--r-btn);
    border: 1px solid var(--line2);
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  .chip:hover {
    border-color: var(--accent);
  }
  .chip.icon {
    width: 30px;
    padding: 0;
    justify-content: center;
  }
  .mono {
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--sec);
  }
  .status {
    gap: 7px;
    border-color: transparent;
    font-weight: 550;
  }
  .status .dot {
    width: 6px;
    height: 6px;
    border-radius: 3px;
    background: currentColor;
  }
  .green {
    color: var(--green);
    background: var(--green-soft);
  }
  .amber {
    color: var(--amber);
    background: color-mix(in srgb, var(--amber) 14%, transparent);
  }
  .red {
    color: var(--red);
    background: color-mix(in srgb, var(--red) 14%, transparent);
  }
  .drawer-toggle {
    display: none;
  }

  /* Below 900 px the chips collapse to icon buttons and the mixer moves into a drawer. */
  @media (max-width: 899px) {
    header {
      gap: 8px;
    }
    .sep,
    .app-name,
    .label {
      display: none;
    }
    .chip {
      width: 30px;
      padding: 0;
      justify-content: center;
    }
    .drawer-toggle {
      display: flex;
    }
  }
</style>
