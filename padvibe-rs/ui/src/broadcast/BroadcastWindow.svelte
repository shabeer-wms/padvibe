<script lang="ts" module>
  /** Going on air asks once per window session; later clicks go straight on air. */
  const CONFIRMED = 'padvibe.airConfirmed';
</script>

<script lang="ts">
  import { onDestroy } from 'svelte';
  import '../components/dialogs/dialog.css';
  import {
    listInputDevices, setInput, setProgramVolume, setSetting, streamGoLive, streamSetTitle, streamStop,
  } from '../lib/api';
  import { act } from '../lib/act';
  import { formatClock, formatElapsed } from '../lib/format';
  import { broadcast, pushNotice } from '../lib/stores';
  import type { InputDeviceView, StreamState } from '../lib/types';
  import ChannelStrip from '../components/ChannelStrip.svelte';
  import DialogHost from '../components/dialogs/DialogHost.svelte';
  import Toasts from '../components/Toasts.svelte';
  import DbMeter from './DbMeter.svelte';
  import EventLog from './EventLog.svelte';
  import { createHistory } from './history';
  import InputStrip from './InputStrip.svelte';
  import ProfileEditor from './ProfileEditor.svelte';
  import StreamGraphs from './StreamGraphs.svelte';

  const b = $derived($broadcast);
  const profiles = $derived(b?.profiles ?? []);
  const onAir = $derived(!!b && b.state !== 'idle');
  const active = $derived(profiles.find((p) => p.id === b?.profileId));
  const STATUS: Record<StreamState, string> = {
    idle: 'OFF AIR',
    connecting: 'CONNECTING',
    live: 'LIVE',
    reconnecting: 'RECONNECTING',
  };
  let settingsOpen = $state(false);

  // The profile in the editor: 'new' is an unsaved one; by default the live one, else the first.
  let picked = $state<number | 'new' | null>(null);
  const selected = $derived(
    picked === 'new' ? null : (profiles.find((p) => p.id === picked) ?? active ?? profiles[0] ?? null),
  );
  const editing = $derived(picked === 'new' || !!selected);

  let confirming = $state(false);
  function goLive() {
    if (!selected) return;
    if (sessionStorage.getItem(CONFIRMED)) act(streamGoLive(selected.id));
    else confirming = true;
  }
  function confirmGoLive() {
    confirming = false;
    if (!selected) return;
    sessionStorage.setItem(CONFIRMED, '1');
    act(streamGoLive(selected.id));
  }

  // The graphs' history: sampled from every broadcast event while the window is open.
  const hist = createHistory();
  let rev = $state(0);
  onDestroy(broadcast.subscribe(($b) => $b && hist.ingest($b, Date.now()) && rev++));
  const graph = $derived.by(() => {
    void rev;
    return { samples: hist.samples.slice(), markers: hist.markers.slice(), now: hist.samples.at(-1)?.t ?? Date.now() };
  });
  const dash = (v: number | null | undefined, f: (n: number) => string = String) => (v == null ? '—' : f(v));

  let devices = $state<InputDeviceView[]>([]);
  const refreshDevices = () =>
    listInputDevices()
      .then((d) => (devices = d))
      .catch((e) => pushNotice(`Could not list input devices: ${e?.message ?? e}`));
  $effect(() => {
    void refreshDevices();
  });
  function addInput() {
    const d = devices[0];
    if (!d) return pushNotice('No input device found');
    act(setInput({
      id: null, deviceName: d.name, channels: d.channels > 1 ? [0, 1] : [0, null], name: `Input ${(b?.inputs.length ?? 0) + 1}`,
      mute: false, toProgram: true, monitor: false, talkover: false,
    }));
  }

  let titleDraft = $state('');
  function setTitle(e: SubmitEvent) {
    e.preventDefault();
    act(streamSetTitle(titleDraft.trim()));
    titleDraft = '';
  }
  let duck = $state<number | null>(null);
</script>

<svelte:window
  onkeydown={(e) => {
    // Escape closes the drawer unless a dialog (a delete confirm) is on top of it
    if (e.key === 'Escape' && settingsOpen && !document.querySelector('[role=dialog]')) settingsOpen = false;
  }}
/>

<div class="win">
  <header>
    <div class="top">
      <span class="status {b?.state ?? 'idle'}" role="status" aria-label="Stream status"><span class="dot"></span>{STATUS[b?.state ?? 'idle']}</span>
      <span
        class="clock"
        class:off={!onAir}
        aria-label="Time on air"
        title={b?.connectedAtMs ? `Connected since ${formatClock(b.connectedAtMs)}` : 'Time on air'}>{formatElapsed(b?.elapsedS ?? 0)}</span
      >
      <button class="profile" onclick={() => (settingsOpen = true)} title="Stream settings">
        <span class="pname" dir="auto">{(onAir ? active : selected)?.name ?? 'No stream profile'}</span>
        {#if (onAir ? active : selected)}
          {@const p = (onAir ? active : selected)!}
          <span class="meta mono">{p.bitrate} kbps {p.format === 'mp3' ? 'MP3' : 'Opus'}</span>
        {/if}
      </button>
      <div class="grow"></div>
      <button class="d-btn" aria-expanded={settingsOpen} aria-controls="stream-settings" onclick={() => (settingsOpen = !settingsOpen)}>Stream settings</button>
      {#if onAir}
        <button class="d-btn stop" onclick={() => act(streamStop())}>Stop</button>
      {:else}
        <button class="d-btn golive" disabled={!selected} onclick={goLive}>Go live</button>
      {/if}
    </div>
    <dl class="stats">
      <div><dt>Listeners</dt><dd aria-label="Listeners">{dash(b?.listeners)}</dd></div>
      <div>
        <dt>Throughput</dt>
        <dd aria-label="Throughput">{onAir ? dash(b?.kbps, (v) => `${Math.round(v)} kbps`) : '—'}</dd>
      </div>
      <div><dt>Sent</dt><dd aria-label="Data sent">{dash(b?.bytesSent, (v) => (v < 1e6 ? `${Math.round(v / 1e3)} KB` : `${(v / 1e6).toFixed(1)} MB`))}</dd></div>
      <div><dt>Reconnects</dt><dd aria-label="Reconnects">{dash(b?.reconnects)}</dd></div>
      <div><dt>Buffer</dt><dd aria-label="Buffer">{dash(b?.bufferMs, (v) => `${Math.round(v)} ms`)}</dd></div>
      <div title="Time from the mixer to the server: Program buffer plus about 50 ms encoder lookahead. Server and player buffering come on top."><dt>Send delay</dt><dd aria-label="Send delay">{dash(b?.bufferMs, (v) => `~${Math.round(v + 50)} ms`)}</dd></div>
      <div class:warn={(b?.overruns ?? 0) > 0}><dt>Overruns</dt><dd aria-label="Overruns">{dash(b?.overruns)}</dd></div>
    </dl>
  </header>

  {#if confirming && !onAir}
    <div class="confirm" role="alertdialog" aria-label="Confirm going live">
      <div class="grow">
        <b>You are about to go on air</b>
        <div class="d-hint">Everything sent to Program streams to <span dir="auto">{selected?.name}</span> ({selected?.host}{selected?.mount}).</div>
      </div>
      <button class="d-btn" onclick={() => (confirming = false)}>Cancel</button>
      <button class="d-btn golive" onclick={confirmGoLive}>Go on air</button>
    </div>
  {/if}
  {#if b?.error}<div class="error" role="alert">{b.error}</div>{/if}

  <div class="main">
    <div class="body">
      <section class="program" aria-label="Program">
        <div class="cap">PROGRAM</div>
        <DbMeter level={b?.programPeak} label="Program" />
        <div class="pgm">
          <ChannelStrip name="Program" master volume={b?.programVolume ?? 1} meters={[]} onvolume={(v) => act(setProgramVolume(v))} />
          <div class="fields">
            <div class="field">
              <span class="d-label">Now playing</span>
              <div class="title" dir="auto" data-testid="now-playing">{b?.title || '—'}</div>
              <form class="row" onsubmit={setTitle}>
                <input class="d-input" dir="auto" aria-label="Manual title" placeholder="Manual title" bind:value={titleDraft} />
                <button class="d-btn small" type="submit">Set</button>
                <button class="d-btn small" type="button" title="Back to the last pad or deck track" onclick={() => act(streamSetTitle(''))}>Auto</button>
              </form>
            </div>
            <label class="field">
              <span class="d-between"><span class="d-label">Talkover duck</span><span class="d-val">{duck ?? b?.duckDb ?? -12} dB</span></span>
              <input
                class="d-range"
                type="range"
                min="-30"
                max="0"
                step="1"
                aria-label="Talkover duck (dB)"
                style:--p="{((duck ?? b?.duckDb ?? -12) + 30) / 0.3}%"
                value={duck ?? b?.duckDb ?? -12}
                oninput={(e) => (duck = Number(e.currentTarget.value))}
                onchange={(e) => {
                  act(setSetting('duckDb', Number(e.currentTarget.value)));
                  duck = null;
                }}
              />
            </label>
            <div class="field row">
              <div class="grow">
                <div class="d-label">Auto-connect</div>
                <div class="d-hint">Go live with the last profile when PadVibe starts</div>
              </div>
              <button class="d-switch" role="switch" aria-label="Auto-connect" aria-checked={b?.autoConnect ?? false} onclick={() => act(setSetting('autoConnect', !b?.autoConnect))}></button>
            </div>
          </div>
        </div>
      </section>

      <div class="panel">
        <StreamGraphs
          samples={graph.samples}
          markers={graph.markers}
          now={graph.now}
          target={(onAir ? active : selected)?.bitrate ?? null}
          showListeners={b?.listeners != null}
        />
      </div>

      <section class="inputs wide" aria-label="Live inputs">
        <div class="cap">
          LIVE INPUTS
          <span class="grow"></span>
          <button class="d-btn small" onclick={refreshDevices}>Refresh devices</button>
          <button class="d-btn small" onclick={addInput}>+ Input</button>
        </div>
        <div class="strips">
          {#each b?.inputs ?? [] as input (input.id)}
            <InputStrip {input} {devices} />
          {:else}
            <div class="d-note">No live inputs. Add a microphone, a Dante channel or a mixer feed.</div>
          {/each}
        </div>
      </section>

      <div class="panel wide"><EventLog entries={b?.log ?? []} /></div>
    </div>
    {#if settingsOpen}
      <aside class="drawer" id="stream-settings" aria-label="Stream settings">
        <div class="cap">
          STREAM SETTINGS
          <span class="grow"></span>
          <button class="d-btn small" aria-label="Close stream settings" onclick={() => (settingsOpen = false)}>Close</button>
        </div>
        <div class="d-list" role="group" aria-label="Profiles">
          {#each profiles as p (p.id)}
            <button class="d-opt" aria-pressed={picked !== 'new' && selected?.id === p.id} onclick={() => (picked = p.id)}>
              <span class="name" dir="auto">{p.name}</span>
              <span class="meta">{p.format === 'mp3' ? 'MP3' : 'Opus'} {p.bitrate}</span>
            </button>
          {/each}
        </div>
        <button class="d-btn small add" onclick={() => (picked = 'new')}>+ Add profile</button>
        {#if editing}
          {#key picked === 'new' ? 'new' : selected?.id}
            <ProfileEditor
              profile={picked === 'new' ? null : selected}
              locked={onAir && selected?.id === b?.profileId && picked !== 'new'}
              onsaved={(id) => (picked = id)}
              ondeleted={() => (picked = null)}
            />
          {/key}
        {/if}
      </aside>
    {/if}
  </div>
  <DialogHost />
  <Toasts />
</div>

<style>
  .win {
    height: 100%;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  header {
    flex: none;
    padding: 12px 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    background: var(--surface);
    border-bottom: 1px solid var(--line);
  }
  .top {
    display: flex;
    align-items: center;
    gap: 14px;
    min-width: 0;
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .status {
    height: 32px;
    padding: 0 14px;
    display: flex;
    flex: none;
    align-items: center;
    gap: 8px;
    border-radius: var(--r-btn);
    font-weight: 750;
    letter-spacing: 0.8px;
    color: var(--sec);
    background: var(--raised);
  }
  .status .dot {
    width: 9px;
    height: 9px;
    border-radius: 5px;
    background: currentColor;
  }
  .status.live {
    color: var(--on-solid);
    background: var(--red);
  }
  .status.live .dot {
    animation: blink 1.4s ease-in-out infinite;
  }
  .status.connecting,
  .status.reconnecting {
    color: var(--amber);
    background: color-mix(in srgb, var(--amber) 14%, transparent);
  }
  @keyframes blink {
    50% {
      opacity: 0.35;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .status.live .dot {
      animation: none;
    }
  }
  .clock {
    flex: none;
    font-family: var(--font-mono);
    font-size: 26px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .clock.off {
    color: var(--ter);
  }
  .profile {
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    padding: 2px 8px;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--text);
    font: inherit;
    cursor: pointer;
  }
  .profile:hover {
    border-color: var(--line2);
  }
  .pname {
    max-width: 100%;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .meta {
    font-size: 12px;
    color: var(--sec);
    white-space: nowrap;
  }
  .mono {
    font-family: var(--font-mono);
  }
  .stats {
    margin: 0;
    display: grid;
    grid-template-columns: repeat(6, minmax(0, 1fr));
    gap: 8px;
  }
  .stats > div {
    min-width: 0;
    padding: 6px 10px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--raised);
  }
  dt {
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.5px;
    color: var(--sec);
  }
  dd {
    margin: 2px 0 0;
    font-family: var(--font-mono);
    font-size: 16px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .stats > .warn {
    border-color: var(--amber);
    background: color-mix(in srgb, var(--amber) 12%, var(--raised));
  }
  .stats > .warn dd {
    color: var(--amber);
  }
  .golive {
    border-color: var(--red);
    background: var(--red);
    color: var(--on-solid);
    font-weight: 600;
  }
  .golive:hover:not(:disabled) {
    filter: brightness(1.1);
    background: var(--red);
  }
  .stop {
    border-color: var(--red);
    color: var(--red);
    font-weight: 600;
  }
  .confirm {
    margin: 12px 16px 0;
    padding: 12px 14px;
    display: flex;
    align-items: center;
    gap: 10px;
    border: 1px solid var(--red);
    border-radius: var(--r-tile);
    background: color-mix(in srgb, var(--red) 10%, var(--surface));
  }
  .error {
    margin: 12px 16px 0;
    padding: 8px 12px;
    border-radius: var(--r-btn);
    font-size: 12px;
    color: var(--amber);
    background: color-mix(in srgb, var(--amber) 12%, transparent);
  }
  .main {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
  }
  .body {
    flex: 1;
    min-width: 0;
    padding: 14px 16px;
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    align-content: start;
    gap: 14px;
    overflow-x: hidden;
    overflow-y: auto;
  }
  .body > section,
  .panel {
    min-width: 0;
    padding: 12px 14px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    border: 1px solid var(--line);
    border-radius: var(--r-tile);
    background: var(--surface);
  }
  .wide {
    grid-column: 1 / -1;
  }
  .cap {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.7px;
    color: var(--sec);
  }
  .pgm {
    display: flex;
    gap: 14px;
    align-items: flex-start;
  }
  .fields {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .field.row,
  form.row {
    flex-direction: row;
    align-items: center;
    display: flex;
    gap: 6px;
  }
  form.row .d-input {
    height: 28px;
    min-width: 0;
    font-size: 12px;
  }
  .title {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .strips {
    display: flex;
    gap: 10px;
    overflow-x: auto;
    padding-bottom: 4px;
  }
  .drawer {
    position: absolute;
    top: 0;
    right: 0;
    bottom: 0;
    z-index: 20;
    width: min(400px, 100%);
    box-sizing: border-box;
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    overflow-y: auto;
    background: var(--surface);
    border-left: 1px solid var(--line);
    box-shadow: var(--shadow-dialog);
  }
  .drawer > :global(*) {
    flex: none;
  }
  .add {
    align-self: flex-start;
  }
  @media (max-width: 799px) {
    .stats {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }
  }
  @media (max-width: 899px) {
    .body {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
