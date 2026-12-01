<script lang="ts">
  import { refreshAudioDevices, selectAudioDevice, setSetting } from '../../lib/api';
  import { act } from '../../lib/act';
  import { state as appState } from '../../lib/stores';

  const BUFFERS = [64, 128, 256, 512, 1024];

  const devices = $derived($appState?.audioDevices ?? []);
  const frames = $derived($appState?.settings.bufferFrames ?? 256);
  const rate = $derived($appState?.engine.sampleRate ?? 48000);
  const ms = (n: number) => ((n / rate) * 1000).toFixed(1);
</script>

<div class="s-group">
  <div class="s-cap">
    OUTPUT DEVICE
    <button class="d-btn small" onclick={() => act(refreshAudioDevices())}>Refresh</button>
  </div>
  {#if devices.length === 0}
    <div class="s-card s-empty">No output devices found. Plug one in and press Refresh.</div>
  {:else}
    <div class="d-list">
      {#each devices as d (d.id)}
        <button class="d-opt" aria-pressed={d.isSelected} onclick={() => act(selectAudioDevice(d.name))}>
          <span class="name" dir="auto">{d.name}</span>
          <span class="meta">{d.isDefault ? 'default · ' : ''}{d.channels} ch</span>
        </button>
      {/each}
    </div>
  {/if}
</div>

<div class="s-group">
  <div class="s-cap">BUFFER SIZE</div>
  <div class="s-card s-field">
    <div class="d-chips" role="group" aria-label="Buffer size">
      {#each BUFFERS as n (n)}
        <button class="d-chip num" aria-pressed={frames === n} onclick={() => act(setSetting('bufferFrames', n))}>{n}</button>
      {/each}
    </div>
    <div class="d-hint">
      {frames} frames is about {ms(frames)} ms at {rate / 1000} kHz. Smaller responds faster but may crackle on a slow
      machine. Changing it restarts the audio engine.
    </div>
  </div>
</div>
