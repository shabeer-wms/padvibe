<script lang="ts">
  import { removeInput, setInput, setInputVolume } from '../lib/api';
  import { act } from '../lib/act';
  import { broadcast, peaks } from '../lib/stores';
  import type { InputConfig, InputDeviceView, InputView } from '../lib/types';
  import ChannelStrip from '../components/ChannelStrip.svelte';

  let { input, devices }: { input: InputView; devices: InputDeviceView[] } = $props();

  // svelte-ignore state_referenced_locally
  const feed = peaks(broadcast, (b) => b?.inputs.find((x) => x.id === input.id)?.level);
  const device = $derived(devices.find((d) => d.name === input.deviceName));
  const count = $derived(device?.channels ?? Math.max(2, (input.channels[1] ?? input.channels[0]) + 1));
  const stereo = $derived(input.channels[1] != null);
  // Mono: every channel. Stereo: pairs from odd channels (1–2, 3–4, …), as the device labels them.
  const options = $derived(
    stereo
      ? Array.from({ length: Math.floor(count / 2) }, (_, k): [number, number | null] => [2 * k, 2 * k + 1])
      : Array.from({ length: count }, (_, c): [number, number | null] => [c, null]),
  );
  const label = ([a, b]: [number, number | null]) => (b == null ? `Ch ${a + 1}` : `${a + 1}–${b + 1}`);

  function update(patch: Partial<InputConfig>) {
    const { level: _l, status: _s, volume: _v, ...cfg } = input;
    act(setInput({ ...cfg, ...patch }));
  }
  function pickDevice(name: string) {
    const d = devices.find((x) => x.name === name);
    update({ deviceName: name, channels: d && d.channels > 1 && stereo ? [0, 1] : [0, null] });
  }
  function mode(st: boolean) {
    if (st === stereo) return;
    const a = input.channels[0] - (input.channels[0] % 2);
    update({ channels: st ? (a + 1 < count ? [a, a + 1] : [0, 1]) : [input.channels[0], null] });
  }
</script>

<div class="input" data-input={input.id} class:muted={input.mute}>
  <input class="name" dir="auto" aria-label="Input name" value={input.name} onchange={(e) => update({ name: e.currentTarget.value.trim() || input.name })} />

  <select class="d-input dev" aria-label="Input device" value={input.deviceName} onchange={(e) => pickDevice(e.currentTarget.value)}>
    {#each devices as d (d.name)}<option value={d.name}>{d.name}</option>{/each}
    {#if !device}<option value={input.deviceName}>{input.deviceName} (unavailable)</option>{/if}
  </select>

  <div class="d-seg small" role="group" aria-label="Channel mode">
    <button aria-pressed={!stereo} onclick={() => mode(false)}>Mono</button>
    <button aria-pressed={stereo} disabled={count < 2} onclick={() => mode(true)}>Stereo</button>
  </div>
  <div class="chans" role="listbox" aria-label="Input channels">
    {#each options as o (o[0])}
      <button
        role="option"
        aria-selected={o[0] === input.channels[0] && o[1] === input.channels[1]}
        onclick={() => update({ channels: o })}>{label(o)}</button
      >
    {/each}
  </div>

  <div class="strip">
    {#if input.status === 'noSignal'}<span class="nosig" role="status">No signal</span>{/if}
    <ChannelStrip
      name={input.name}
      volume={input.volume}
      meters={[{ channel: 'l' }, { channel: 'r' }]}
      {feed}
      onvolume={(v) => act(setInputVolume(input.id, v))}
    />
  </div>

  <div class="btns">
    <button class="tog air" aria-pressed={input.toProgram} title="Send to the Program (on-air) mix" onclick={() => update({ toProgram: !input.toProgram })}>Air</button>
    <button class="tog mute" aria-pressed={input.mute} onclick={() => update({ mute: !input.mute })}>Mute</button>
    <button class="tog" aria-pressed={input.monitor} title="Hear it on the main output" onclick={() => update({ monitor: !input.monitor })}>Monitor</button>
    <button class="tog" aria-pressed={input.talkover} title="Lowers music on air while this input has signal" onclick={() => update({ talkover: !input.talkover })}>Talkover</button>
  </div>
  <button class="d-btn small quiet-danger" aria-label="Remove {input.name}" onclick={() => act(removeInput(input.id))}>Remove</button>
</div>

<style>
  .input {
    width: 150px;
    flex: none;
    box-sizing: border-box;
    padding: 10px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    border: 1px solid var(--line);
    border-radius: var(--r-tile);
    background: var(--surface);
  }
  .name {
    min-width: 0;
    height: 26px;
    padding: 0 6px;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--text);
    font: inherit;
    font-weight: 600;
  }
  .name:hover,
  .name:focus {
    border-color: var(--line2);
    outline: none;
  }
  .dev {
    height: 28px;
    padding: 0 6px;
    font-size: 11.5px;
  }
  .d-seg.small {
    margin: 0;
  }
  .chans {
    flex: none;
    height: 96px;
    overflow-y: auto;
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    align-content: start;
    gap: 3px;
    padding: 3px;
    border: 1px solid var(--line);
    border-radius: 6px;
    scrollbar-width: thin;
  }
  .chans button {
    height: 22px;
    padding: 0;
    border: 1px solid var(--line2);
    border-radius: 5px;
    background: transparent;
    color: var(--sec);
    font-family: var(--font-mono);
    font-size: 10.5px;
    cursor: pointer;
  }
  .chans button[aria-selected='true'] {
    border-color: var(--accent);
    color: var(--accent);
  }
  .strip {
    position: relative;
    display: flex;
    justify-content: center;
  }
  .nosig {
    position: absolute;
    top: 40%;
    z-index: 2;
    padding: 2px 6px;
    border-radius: 5px;
    background: color-mix(in srgb, var(--amber) 18%, var(--surface));
    color: var(--amber);
    font-size: 11px;
    font-weight: 600;
  }
  .muted .strip {
    opacity: 0.55;
  }
  .btns {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 4px;
  }
  .tog {
    height: 26px;
    border: 1px solid var(--line2);
    border-radius: 6px;
    background: transparent;
    color: var(--sec);
    font: inherit;
    font-size: 11.5px;
    cursor: pointer;
  }
  .tog[aria-pressed='true'] {
    border-color: var(--accent);
    color: var(--accent);
  }
  .tog.air[aria-pressed='true'] {
    border-color: var(--red);
    color: var(--red);
  }
  .tog.mute[aria-pressed='true'] {
    border-color: var(--amber);
    background: color-mix(in srgb, var(--amber) 14%, transparent);
    color: var(--amber);
  }
  .chans button:focus-visible,
  .tog:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
