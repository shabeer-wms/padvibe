<script lang="ts">
  // The Sound Hardware page: driver, sample rate, buffer, then the outputs or the live inputs.
  import { refreshAudioDevices, selectAudioDevice, setSetting } from '../../lib/api';
  import { act } from '../../lib/act';
  import { broadcast, state as appState } from '../../lib/stores';
  import LiveInputs from '../../broadcast/LiveInputs.svelte';

  const BUFFERS = [64, 128, 256, 512, 1024];
  const RATES = [null, 44100, 48000, 96000];
  type Pair = [number, number] | null;

  const settings = $derived($appState?.settings);
  const devices = $derived($appState?.audioDevices ?? []);
  const frames = $derived(settings?.bufferFrames ?? 256);
  const hosts = $derived($appState?.audioHosts ?? []);
  const host = $derived(settings?.audioHost ?? 'default');
  const wanted = $derived(settings?.sampleRate ?? null);
  const actual = $derived($appState?.engine.sampleRate ?? null);
  const rate = $derived(actual ?? 48000);
  const ms = (n: number) => ((n / rate) * 1000).toFixed(1);

  const main = $derived(settings?.selectedAudioDeviceName ?? null);
  const mainName = $derived(main ?? devices.find((d) => d.isDefault)?.name ?? null);
  let tab = $state<'output' | 'input'>('output');

  /** Stereo pairs of a device (a mono device has its one channel). */
  function pairs(name: string | null): { value: string; label: string }[] {
    const count = devices.find((d) => d.name === name)?.channels ?? 2;
    return Array.from({ length: Math.max(1, Math.floor(count / 2)) }, (_, k) => ({
      value: `${2 * k},${2 * k + 1}`,
      label: count < 2 ? '1' : `${2 * k + 1}–${2 * k + 2}`,
    }));
  }

  interface Row {
    label: string;
    device: string | null;
    channels: Pair;
    /** What no device means. */
    none: string;
    pickDevice: (name: string) => void;
    channelsKey: string;
    /** The device the channels are of; null: nothing to choose. */
    of: string | null;
  }

  /** An override row stored as `<key>Device` / `<key>Channels`. A new device starts on its first pair. */
  function override(label: string, key: string, none: string, device: string | null, channels: Pair): Row {
    const pickDevice = (name: string) =>
      act(setSetting(`${key}Channels`, '').then(() => setSetting(`${key}Device`, name)));
    return { label, device, channels, none, pickDevice, channelsKey: `${key}Channels`, of: device };
  }

  const rows = $derived.by((): Row[] => {
    if (!settings) return [];
    const decks = Array.from({ length: $appState?.decks?.count ?? 0 }, (_, d) =>
      override(`Deck ${d + 1}`, `deck${d + 1}`, 'Main', settings.deckOutputs[d]?.device ?? null, settings.deckOutputs[d]?.channels ?? null),
    );
    return [
      {
        label: 'Main', device: main, channels: settings.mainChannels, none: 'System default',
        pickDevice: (name) => act(selectAudioDevice(name || null)), channelsKey: 'mainChannels', of: mainName,
      },
      override('Headphones', 'cue', 'None', $broadcast?.cueDevice ?? null, $broadcast?.cueChannels ?? null),
      override('Booth', 'booth', 'None', settings.booth.device, settings.booth.channels),
      ...decks,
    ];
  });

  const value = (c: Pair) => (c ?? [0, 1]).join(',');
  const onMain = (r: Row) => r.label !== 'Main' && r.device !== null && r.device === mainName && value(r.channels) === value(settings?.mainChannels ?? null);
</script>

{#if hosts.length > 1}
  <div class="s-group">
    <div class="s-cap">DRIVER</div>
    <div class="s-card s-field">
      <div class="d-chips" role="group" aria-label="Driver">
        {#each ['default', ...hosts] as h (h)}
          <button class="d-chip" aria-pressed={host === h} onclick={() => act(setSetting('audioHost', h))}>{h === 'default' ? 'Default' : h}</button>
        {/each}
      </div>
      <div class="d-hint">
        Devices of this driver are listed by name, those of the others as "ASIO: …" or "WASAPI: …", and both kinds work at
        the same time. Changing it restarts the audio engine and clears the chosen outputs.
      </div>
      {#if hosts.includes('ASIO')}
        <div class="d-hint">
          Only one ASIO driver can be open at a time: use the same ASIO device for every ASIO input and output. WASAPI
          devices can be used beside it. If ASIO devices are missing from the lists, press Query devices.
        </div>
      {/if}
    </div>
  </div>
{/if}

<div class="s-group">
  <div class="s-cap">
    SAMPLE RATE
    <button class="d-btn small" onclick={() => act(refreshAudioDevices())}>Query devices</button>
  </div>
  <div class="s-card s-field">
    <div class="d-chips" role="group" aria-label="Sample rate">
      {#each RATES as r (r)}
        <button class="d-chip num" aria-pressed={wanted === r} onclick={() => act(setSetting('sampleRate', r ?? 'auto'))}>{r === null ? 'Auto' : `${r / 1000} kHz`}</button>
      {/each}
    </div>
    <div class="d-hint">
      {actual ? `Running at ${actual / 1000} kHz.` : 'No output open yet.'} A device without the chosen rate uses its own.
      Applies after Restart engine.
    </div>
  </div>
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
      machine. Applies after Restart engine.
    </div>
  </div>
</div>

<div class="d-seg" role="tablist" aria-label="Outputs or inputs">
  <button role="tab" aria-selected={tab === 'output'} onclick={() => (tab = 'output')}>Output</button>
  <button role="tab" aria-selected={tab === 'input'} onclick={() => (tab = 'input')}>Input</button>
</div>

{#if tab === 'output'}
  <div class="s-group">
    {#if devices.length === 0}
      <div class="s-card s-empty">No output devices found. Plug one in and press Query devices.</div>
    {/if}
    <div class="s-card">
      {#each rows as r (r.label)}
        <div class="s-row tight" data-output={r.label}>
          <span class="who title">{r.label}</span>
          <select class="d-input grow" aria-label="{r.label} device" value={r.device ?? ''} onchange={(e) => r.pickDevice(e.currentTarget.value)}>
            <option value="">{r.none}</option>
            {#each devices as d (d.name)}<option value={d.name}>{d.name}</option>{/each}
            {#if r.device && !devices.some((d) => d.name === r.device)}<option value={r.device}>{r.device} (unavailable)</option>{/if}
          </select>
          <select class="d-input chans" aria-label="{r.label} channels" disabled={!r.of} value={value(r.channels)} onchange={(e) => act(setSetting(r.channelsKey, e.currentTarget.value))}>
            {#each pairs(r.of) as p (p.value)}<option value={p.value}>{p.label}</option>{/each}
          </select>
        </div>
        {#if onMain(r)}
          <div class="s-row tight d-hint">{r.label} is on the same pair as Main{r.label === 'Booth' ? ', so it adds nothing' : ': it will be heard on Main'}.</div>
        {/if}
      {/each}
    </div>
    <div class="d-hint">
      Booth is a copy of the Main mix at the same level. Deck choices apply the next time a deck starts. None of these
      changes what goes on air.
    </div>
  </div>
{:else}
  <div class="s-group">
    <LiveInputs />
  </div>
{/if}

<style>
  .d-seg {
    align-self: flex-start;
  }
  .who {
    width: 90px;
    flex: none;
  }
  select {
    height: 30px;
    min-width: 0;
    font-size: 12px;
  }
  .chans {
    width: 80px;
    flex: none;
  }
</style>
