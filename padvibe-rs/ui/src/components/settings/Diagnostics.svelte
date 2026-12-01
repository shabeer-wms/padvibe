<script lang="ts">
  import { restartEngine } from '../../lib/api';
  import { act } from '../../lib/act';
  import { copyText } from '../../lib/clipboard';
  import { state as appState } from '../../lib/stores';

  const engine = $derived($appState?.engine);
  const eng = $derived(
    engine?.status === 'ready'
      ? { cls: 'green', text: 'Engine ready' }
      : engine?.status === 'error'
        ? { cls: 'red', text: 'Engine error' }
        : { cls: 'amber', text: 'Engine starting…' },
  );
  const ports = $derived([
    { name: 'HTTP API', row: 'API', port: 9696, st: $appState?.http },
    { name: 'Timer socket', row: 'Timer socket', port: 9697, st: $appState?.timerSocket },
  ]);
  // Last error only means something in the error state; while starting, the message is progress.
  const starting = $derived(engine?.status === 'starting' && !!engine.message);
  const lastError = $derived(engine?.status === 'error' ? (engine.message ?? 'None') : 'None');
  const device = $derived(engine?.deviceName ?? $appState?.settings.selectedAudioDeviceName ?? 'Default output');
</script>

<div class="s-group">
  <div class="s-cap">STATUS</div>
  <div class="pills">
    <span class="pill {eng.cls}"><span class="s-dot"></span>{eng.text}</span>
    {#each ports as p (p.port)}
      <span class="pill {p.st?.kind === 'unavailable' ? 'red' : 'green'}">
        <span class="s-dot"></span>{p.name} :{p.port}
      </span>
    {/each}
  </div>
  {#each ports as p (p.port)}
    {#if p.st?.kind === 'unavailable'}
      <div class="s-warn red" data-row role="alert">{p.row} unavailable: {p.st.reason}</div>
    {/if}
  {/each}
</div>

<div class="s-group">
  <div class="s-cap">AUDIO</div>
  <div class="s-card">
    <div class="s-row tight">
      <span class="grow">Output device</span>
      <span class="s-mono" dir="auto">{device}</span>
    </div>
    <div class="s-row tight">
      <span class="grow">Sample rate</span>
      <span class="s-mono">{engine?.sampleRate ? `${engine.sampleRate / 1000} kHz` : 'not running'}</span>
    </div>
    <div class="s-row">
      <div class="grow">
        <div class="title">{starting ? 'Status' : 'Last error'}</div>
        <div class="d-hint" dir="auto">{starting ? engine?.message : lastError}</div>
      </div>
      <button class="d-btn small" onclick={() => act(restartEngine())}>Restart engine</button>
    </div>
  </div>
</div>

<div class="s-group">
  <div class="s-cap">LOG FILE</div>
  <div class="s-card">
    <div class="s-row">
      <div class="grow s-url" style="margin-top: 0">{$appState?.logPath ?? ''}</div>
      <button class="d-btn small" onclick={() => copyText($appState?.logPath ?? '')}>Copy</button>
    </div>
  </div>
</div>

<style>
  .pills {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .pill {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    height: 28px;
    padding: 0 12px;
    border-radius: 14px;
    font-size: 12px;
    font-weight: 550;
  }
  .pill .s-dot {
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
  .s-warn.red {
    color: color-mix(in srgb, var(--red) 55%, var(--text));
  }
</style>
