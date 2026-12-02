<script lang="ts">
  import type { SettingsSection } from '../../lib/dialogs';
  import Audio from '../settings/Audio.svelte';
  import Diagnostics from '../settings/Diagnostics.svelte';
  import General from '../settings/General.svelte';
  import Integrations from '../settings/Integrations.svelte';
  import Midi from '../settings/Midi.svelte';
  import '../settings/settings.css';
  import Modal from './Modal.svelte';

  // Contract kept by DialogHost: `section` is the rail section to open on, `onclose` closes it.
  let { section, onclose }: { section: SettingsSection; onclose: () => void } = $props();

  const SECTIONS: { id: SettingsSection; label: string; icon: string }[] = [
    { id: 'general', label: 'General', icon: 'M4 7h9M17 7h3M4 17h3M11 17h9' },
    { id: 'audio', label: 'Sound Hardware', icon: 'M4 9v6h4l5 4V5L8 9H4zM17 8.5a5 5 0 0 1 0 7' },
    { id: 'midi', label: 'MIDI', icon: 'M3 8a3 3 0 0 1 3-3h12a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3zM7 15v-3M11 15v-5M15 15v-4' },
    { id: 'integrations', label: 'Integrations', icon: 'M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1' },
    { id: 'diagnostics', label: 'Diagnostics', icon: 'M3 12h4l3-8 4 16 3-8h4' },
  ];

  // svelte-ignore state_referenced_locally
  let current = $state(section);
  const active = $derived(SECTIONS.find((s) => s.id === current)!);
</script>

<Modal label="Settings" width={900} {onclose}>
  <div class="shell">
    <nav aria-label="Settings sections">
      <div class="nav-title">Settings</div>
      {#each SECTIONS as s (s.id)}
        <button aria-current={current === s.id ? 'page' : undefined} onclick={() => (current = s.id)}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d={s.icon} /></svg>
          <span>{s.label}</span>
        </button>
      {/each}
    </nav>
    <section aria-label={active.label}>
      <div class="head">
        <h2>{active.label}</h2>
        <button class="d-x" aria-label="Close" onclick={onclose}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18" /></svg>
        </button>
      </div>
      <div class="content">
        {#if current === 'general'}<General />
        {:else if current === 'audio'}<Audio />
        {:else if current === 'midi'}<Midi />
        {:else if current === 'integrations'}<Integrations />
        {:else}<Diagnostics />{/if}
      </div>
    </section>
  </div>
</Modal>

<style>
  .shell {
    display: flex;
    height: min(660px, calc(100vh - 32px));
    min-height: 0;
  }
  nav {
    width: 220px;
    flex: none;
    box-sizing: border-box;
    padding: 18px 10px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    background: var(--bg);
    border-right: 1px solid var(--line);
    overflow-y: auto;
  }
  .nav-title {
    padding: 0 10px 14px;
    font-size: 15px;
    font-weight: 650;
  }
  nav button {
    height: 34px;
    flex: none;
    padding: 0 10px;
    display: flex;
    align-items: center;
    gap: 10px;
    border: 0;
    border-radius: var(--r-btn);
    background: transparent;
    color: var(--sec);
    font: inherit;
    font-weight: 500;
    text-align: start;
    cursor: pointer;
  }
  nav button:hover {
    color: var(--text);
  }
  nav button[aria-current='page'] {
    background: var(--raised);
    box-shadow: inset 0 0 0 1px var(--line);
    color: var(--text);
    font-weight: 600;
  }
  nav button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  section {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .head {
    flex: none;
    padding: 18px 20px 0 28px;
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  h2 {
    margin: 0;
    font-size: 18px;
    font-weight: 650;
    letter-spacing: -0.2px;
  }
  .content {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 18px 28px 24px;
    display: flex;
    flex-direction: column;
    gap: 22px;
  }

  /* Narrow windows: the rail becomes a segmented chip strip above the pane. */
  @media (max-width: 699px) {
    .shell {
      flex-direction: column;
    }
    nav {
      width: auto;
      flex-direction: row;
      gap: 2px;
      margin: 12px 16px 0;
      padding: 3px;
      border: 0;
      border-radius: 9px;
      background: var(--raised);
      overflow-x: auto;
      overflow-y: hidden;
    }
    .nav-title,
    nav svg {
      display: none;
    }
    nav button {
      height: 28px;
      padding: 0 12px;
      border-radius: 7px;
      font-size: 12.5px;
      white-space: nowrap;
    }
    nav button[aria-current='page'] {
      background: var(--seg-on);
      box-shadow: none;
      border: 1px solid var(--line2);
    }
    .head {
      padding: 10px 12px 0 16px;
    }
    .content {
      padding: 14px 16px 20px;
    }
  }
</style>
