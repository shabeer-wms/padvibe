<script lang="ts">
  import { restartEngine } from '../lib/api';
  import { act } from '../lib/act';
  import { openSettings } from '../lib/dialogs';
  import { state as appState } from '../lib/stores';

  /** Lets the user past a failed start (to edit pads without sound). */
  let { oncontinue }: { oncontinue?: () => void } = $props();

  const fatal = $derived($appState?.startupError ?? null);
  const engine = $derived($appState?.engine);
  const failed = $derived(!fatal && engine?.status === 'error');
  const status = $derived(engine?.message ?? 'Opening the audio device…');
</script>

<div class="splash">
  <svg width="64" height="64" viewBox="0 0 24 24" aria-hidden="true"><rect width="24" height="24" rx="7" fill="var(--accent-solid)" /><rect x="5.5" y="5.5" width="5.5" height="5.5" rx="1.6" fill="var(--on-solid)" /><rect x="13" y="5.5" width="5.5" height="5.5" rx="1.6" fill="var(--on-solid)" opacity="0.5" /><rect x="5.5" y="13" width="5.5" height="5.5" rx="1.6" fill="var(--on-solid)" opacity="0.5" /><rect x="13" y="13" width="5.5" height="5.5" rx="1.6" fill="var(--on-solid)" /></svg>
  <h1>PadVibe</h1>
  <p class="tag">Professional Audio Bus Engine</p>

  {#if fatal}
    <div class="box" role="alert">
      <strong>PadVibe cannot start</strong>
      <span dir="auto">{fatal}</span>
    </div>
  {:else if failed}
    <div class="box" role="alert">
      <strong>The audio engine did not start</strong>
      <span dir="auto">{engine?.message ?? 'Unknown error'}</span>
    </div>
    <div class="actions">
      <button class="d-btn" onclick={() => act(restartEngine())}>Restart engine</button>
      <button class="d-btn" onclick={() => openSettings('audio')}>Open settings</button>
      <button class="d-btn link" onclick={() => oncontinue?.()}>Continue without audio</button>
    </div>
  {:else}
    <p class="status" aria-live="polite">{$appState ? status : 'Starting…'}</p>
    <div class="bar" role="progressbar" aria-label="Starting the audio engine"><span></span></div>
  {/if}
</div>

<style>
  .splash {
    height: 100%;
    box-sizing: border-box;
    padding: 24px;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    text-align: center;
  }
  h1 {
    margin: 12px 0 0;
    font-size: 28px;
    font-weight: 650;
    letter-spacing: -0.4px;
  }
  .tag {
    margin: 0;
    color: var(--sec);
  }
  .status {
    margin: 22px 0 0;
    font-size: 12.5px;
    color: var(--sec);
  }
  .bar {
    width: 240px;
    height: 3px;
    margin-top: 4px;
    border-radius: 2px;
    background: var(--track);
    overflow: hidden;
  }
  .bar span {
    display: block;
    width: 40%;
    height: 100%;
    border-radius: 2px;
    background: var(--accent);
    animation: slide 1.2s ease-in-out infinite;
  }
  @keyframes slide {
    from {
      transform: translateX(-100%);
    }
    to {
      transform: translateX(250%);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .bar span {
      animation: none;
      width: 100%;
      opacity: 0.5;
    }
  }
  .box {
    max-width: 460px;
    margin-top: 22px;
    padding: 12px 16px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    border: 1px solid color-mix(in srgb, var(--red) 55%, transparent);
    border-radius: var(--r-tile);
    background: color-mix(in srgb, var(--red) 12%, transparent);
    color: color-mix(in srgb, var(--red) 40%, var(--text));
    font-size: 12.5px;
    line-height: 1.5;
    overflow-wrap: anywhere;
  }
  .actions {
    margin-top: 14px;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 8px 12px;
  }
</style>
