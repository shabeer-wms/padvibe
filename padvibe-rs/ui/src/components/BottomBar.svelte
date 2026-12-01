<script lang="ts">
  import { stopAll } from '../lib/api';
  import { act } from '../lib/act';
  import { transport } from '../lib/stores';

  const urgency = $derived($transport?.urgency ?? 'normal');
</script>

<footer>
  <div class="playing"><span class="dot"></span>{$transport?.activeVoices ?? 0} playing</div>
  <div class="grow"></div>
  <div class="remaining">
    <span class="label">REMAINING</span>
    <span class="time {urgency}">{$transport?.formattedRemaining ?? '00:00'}</span>
  </div>
  <button class="stop" onclick={() => act(stopAll())}>
    <svg width="12" height="12" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="5" y="5" width="14" height="14" rx="2" /></svg>
    Stop all <kbd>Space</kbd>
  </button>
</footer>

<style>
  footer {
    height: 52px;
    flex: none;
    box-sizing: border-box;
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 0 16px;
    background: var(--surface);
    border-top: 1px solid var(--line);
  }
  .playing {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
    color: var(--sec);
  }
  .dot {
    width: 6px;
    height: 6px;
    border-radius: 3px;
    background: var(--green);
  }
  .grow {
    flex: 1;
  }
  .remaining {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }
  .label {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.7px;
    color: var(--sec);
  }
  .time {
    font-family: var(--font-mono);
    font-size: 22px;
    font-weight: 600;
    letter-spacing: -0.5px;
    color: var(--accent);
  }
  .time.warn {
    color: var(--amber);
  }
  .time.critical,
  .time.blink {
    color: var(--red);
  }
  .time.blink {
    animation: blink 0.8s steps(1) infinite;
  }
  @keyframes blink {
    50% {
      opacity: 0.45;
    }
  }
  .stop {
    height: 34px;
    padding: 0 14px 0 12px;
    display: flex;
    align-items: center;
    gap: 8px;
    border: 0;
    border-radius: var(--r-btn);
    background: var(--red);
    color: white;
    font: inherit;
    font-size: 12.5px;
    font-weight: 600;
    cursor: pointer;
  }
  .stop:hover {
    filter: brightness(1.1);
  }
  kbd {
    font-family: var(--font-mono);
    font-size: 10.5px;
    font-weight: 500;
    padding: 1px 6px;
    border-radius: 4px;
    background: color-mix(in srgb, white 20%, transparent);
  }
</style>
