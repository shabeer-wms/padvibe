<script lang="ts">
  import { openWindow } from '../lib/api';
  import { act } from '../lib/act';
  import { broadcast, engineStatus, state as appState } from '../lib/stores';
  import { formatElapsed } from '../lib/format';
  import { paintColor, paintMode } from '../lib/padModes';
  import { paletteEntries } from '../lib/theme';
  import BankTabs from './BankTabs.svelte';
  import LogoMark from './LogoMark.svelte';
  import AudioMenu from './topbar/AudioMenu.svelte';
  import EngineMenu from './topbar/EngineMenu.svelte';
  import MidiMenu from './topbar/MidiMenu.svelte';
  import SettingsMenu from './topbar/SettingsMenu.svelte';
  import TimerMenu from './topbar/TimerMenu.svelte';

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
  // One popover at a time: the id of the open one and the button it hangs from.
  let pop = $state<{ id: string; anchor: HTMLElement } | null>(null);
  const toggle = (id: string, e: MouseEvent) => {
    pop = pop?.id === id ? null : { id, anchor: e.currentTarget as HTMLElement };
  };
  const close = () => (pop = null);
  const midi = $derived($appState?.settings.midiDeviceName ?? 'No MIDI');
  const air = $derived.by(() => {
    const b = $broadcast;
    if (b?.state === 'live') return { cls: 'live', text: b.listeners != null ? `LIVE · ${b.listeners}` : 'LIVE' };
    if (b?.state === 'connecting') return { cls: 'amber', text: 'Connecting…' };
    if (b?.state === 'reconnecting') return { cls: 'amber', text: 'Reconnecting…' };
    return { cls: 'off', text: 'Off air' };
  });
</script>

<header>
  <div class="brand">
    <LogoMark size={18} />
    <span class="app-name">PadVibe</span>
  </div>
  <div class="sep"></div>
  <BankTabs />
  <div class="paint" role="group" aria-label="Paint mode">
    <button class="chip icon" class:on={$paintMode} aria-pressed={$paintMode} aria-label="Paint mode" title="Paint mode: click pads to colour them" onclick={() => paintMode.update((v) => !v)}>
      <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 3l3 3-9.5 9.5-3-3zM8.5 12.5L6 15c-1.5 1.5-1 4-3 5 3 1 6 0 7-2l1.5-2.5" /></svg>
    </button>
    {#if $paintMode}
      <div class="swatches" role="radiogroup" aria-label="Paint colour">
        <button class="sw default" role="radio" aria-checked={$paintColor === null} aria-label="Default colour" title="Default" onclick={() => paintColor.set(null)}></button>
        {#each paletteEntries as c (c.hex)}
          <button class="sw" role="radio" aria-checked={$paintColor === c.argb} aria-label={c.name} title={c.name} style:background={c.hex} onclick={() => paintColor.set(c.argb)}></button>
        {/each}
      </div>
    {/if}
  </div>
  <div class="grow"></div>

  <button class="chip onair {air.cls}" aria-label="Broadcast: {air.text}{$broadcast?.record?.recording ? ', recording' : ''}" title="Open the Broadcast window" onclick={() => act(openWindow('broadcast'))}>
    <span class="dot"></span><span class="label">{air.text}</span
    >{#if $broadcast?.record?.recording}<span class="rec">REC {formatElapsed($broadcast.record.elapsedS)}</span>{/if}
  </button>
  <button class="chip status {ui.cls}" title={demo ? 'No audio engine: sample data only' : (engine?.message ?? ui.text)} aria-haspopup="menu" aria-expanded={pop?.id === 'engine'} onclick={(e) => toggle('engine', e)}>
    <span class="dot"></span><span class="label">{ui.text}</span>
  </button>
  <button class="chip" aria-label="Audio output" title="{device} {rate}" aria-haspopup="menu" aria-expanded={pop?.id === 'audio'} onclick={(e) => toggle('audio', e)}>
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 9v6h4l5 4V5L8 9H4zM17 8.5a5 5 0 0 1 0 7" /></svg>
    <span class="label">{device}</span>
    {#if rate}<span class="label mono">{rate}</span>{/if}
  </button>
  <button class="chip" aria-label="MIDI input" title={midi} aria-haspopup="menu" aria-expanded={pop?.id === 'midi'} onclick={(e) => toggle('midi', e)}>
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="5" width="18" height="14" rx="3" /><path d="M7 15v-3M11 15v-5M15 15v-4M19 15v-2" /></svg>
    <span class="label">{midi}</span>
  </button>
  <button class="chip icon" aria-label="Open timer window" aria-haspopup="menu" aria-expanded={pop?.id === 'timer'} onclick={(e) => toggle('timer', e)}>
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="13" r="8" /><path d="M12 9v4l2.5 2M9.5 2.5h5" /></svg>
  </button>
  <button class="chip icon" aria-label="Settings" aria-haspopup="menu" aria-expanded={pop?.id === 'settings'} onclick={(e) => toggle('settings', e)}>
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" aria-hidden="true"><path d="M4 7h9M17 7h3M4 17h3M11 17h9" /><circle cx="15" cy="7" r="2" /><circle cx="9" cy="17" r="2" /></svg>
  </button>
  <button class="chip icon drawer-toggle" aria-label="Toggle mixer" aria-expanded={mixerOpen} onclick={ontogglemixer}>
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" aria-hidden="true"><path d="M6 4v16M12 4v16M18 4v16" /><circle cx="6" cy="14" r="2" fill="var(--surface)" /><circle cx="12" cy="8" r="2" fill="var(--surface)" /><circle cx="18" cy="12" r="2" fill="var(--surface)" /></svg>
  </button>
</header>

{#if pop}
  {#if pop.id === 'engine'}<EngineMenu anchor={pop.anchor} onclose={close} />
  {:else if pop.id === 'audio'}<AudioMenu anchor={pop.anchor} onclose={close} />
  {:else if pop.id === 'midi'}<MidiMenu anchor={pop.anchor} onclose={close} />
  {:else if pop.id === 'timer'}<TimerMenu anchor={pop.anchor} onclose={close} />
  {:else}<SettingsMenu anchor={pop.anchor} onclose={close} />{/if}
{/if}

<style>
  .paint {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: none;
  }
  .chip.on {
    border-color: var(--accent);
    color: var(--accent);
  }
  .swatches {
    display: flex;
    gap: 3px;
  }
  .sw {
    width: 16px;
    height: 16px;
    padding: 0;
    border: 2px solid transparent;
    border-radius: 4px;
    cursor: pointer;
  }
  .sw.default {
    background: repeating-linear-gradient(45deg, var(--line2) 0 3px, transparent 3px 6px);
    border-color: var(--line2);
  }
  .sw[aria-checked='true'] {
    border-color: var(--text);
  }
  .sw:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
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
  .onair {
    gap: 7px;
    border-color: transparent;
    font-weight: 550;
  }
  .onair .dot {
    width: 6px;
    height: 6px;
    border-radius: 3px;
    background: currentColor;
  }
  .onair.off {
    color: var(--sec);
    background: var(--raised);
  }
  .rec {
    padding: 0 5px;
    border-radius: 4px;
    background: var(--red);
    color: var(--on-solid);
    font-family: var(--font-mono);
    font-size: 11px;
    font-weight: 600;
    white-space: nowrap;
  }
  .onair.live {
    color: var(--on-solid);
    background: var(--red);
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
