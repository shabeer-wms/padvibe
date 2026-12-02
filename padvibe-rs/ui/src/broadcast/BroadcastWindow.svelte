<script lang="ts" module>
  /** Going on air asks once per window session; later clicks go straight on air. */
  const CONFIRMED = 'padvibe.airConfirmed';
</script>

<script lang="ts">
  import '../components/dialogs/dialog.css';
  import {
    listInputDevices, setInput, setProgramVolume, setSetting, streamGoLive, streamSetTitle, streamStop,
  } from '../lib/api';
  import { act } from '../lib/act';
  import { formatElapsed } from '../lib/format';
  import { broadcast, peaks, pushNotice } from '../lib/stores';
  import type { InputDeviceView, StreamState } from '../lib/types';
  import ChannelStrip from '../components/ChannelStrip.svelte';
  import DialogHost from '../components/dialogs/DialogHost.svelte';
  import Toasts from '../components/Toasts.svelte';
  import InputStrip from './InputStrip.svelte';
  import ProfileEditor from './ProfileEditor.svelte';

  const b = $derived($broadcast);
  const profiles = $derived(b?.profiles ?? []);
  const onAir = $derived(!!b && b.state !== 'idle');
  const active = $derived(profiles.find((p) => p.id === b?.profileId));
  const STATUS: Record<StreamState, string> = {
    idle: 'Off air',
    connecting: 'Connecting…',
    live: 'On air',
    reconnecting: 'Reconnecting…',
  };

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

  const programFeed = peaks(broadcast, ($b) => $b?.programPeak);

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

<div class="win">
  <header>
    <span class="status {b?.state ?? 'idle'}" role="status" aria-label="Stream status"><span class="dot"></span>{STATUS[b?.state ?? 'idle']}</span>
    {#if onAir && active}
      <span class="meta" dir="auto">{active.name}</span>
      <span class="meta mono">{active.bitrate} kbps {active.format === 'mp3' ? 'MP3' : 'Opus'}</span>
      <span class="meta mono" aria-label="Time on air">{formatElapsed(b?.elapsedS ?? 0)}</span>
      {#if b?.listeners != null}<span class="meta" aria-label="Listeners">{b.listeners} listening</span>{/if}
    {/if}
    <div class="grow"></div>
    {#if onAir}
      <button class="d-btn stop" onclick={() => act(streamStop())}>Stop</button>
    {:else}
      <button class="d-btn golive" disabled={!selected} onclick={goLive}>Go live</button>
    {/if}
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

  <div class="body">
    <section class="profiles" aria-label="Stream profiles">
      <div class="cap">STREAM PROFILES</div>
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
    </section>

    <section class="program" aria-label="Program">
      <div class="cap">PROGRAM</div>
      <ChannelStrip
        name="Program"
        master
        volume={b?.programVolume ?? 1}
        meters={[{ channel: 'l' }, { channel: 'r' }]}
        feed={programFeed}
        onvolume={(v) => act(setProgramVolume(v))}
      />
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
    </section>

    <section class="inputs" aria-label="Live inputs">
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
    height: 52px;
    flex: none;
    box-sizing: border-box;
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 0 16px;
    background: var(--surface);
    border-bottom: 1px solid var(--line);
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .status {
    height: 28px;
    padding: 0 12px;
    display: flex;
    align-items: center;
    gap: 8px;
    border-radius: var(--r-btn);
    font-weight: 650;
    color: var(--sec);
    background: var(--raised);
  }
  .status .dot {
    width: 8px;
    height: 8px;
    border-radius: 4px;
    background: currentColor;
  }
  .status.live {
    color: var(--on-solid);
    background: var(--red);
  }
  .status.connecting,
  .status.reconnecting {
    color: var(--amber);
    background: color-mix(in srgb, var(--amber) 14%, transparent);
  }
  .meta {
    font-size: 12px;
    color: var(--sec);
    white-space: nowrap;
  }
  .mono {
    font-family: var(--font-mono);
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
  .body {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: minmax(300px, 380px) 260px minmax(0, 1fr);
    overflow: auto;
  }
  section {
    min-width: 0;
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    border-right: 1px solid var(--line);
    overflow-y: auto;
  }
  section:last-child {
    border-right: 0;
  }
  section > :global(*) {
    flex: none;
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
  .add {
    align-self: flex-start;
  }
  .program {
    align-items: stretch;
  }
  .program :global(.strip.master) {
    align-self: center;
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
  @media (max-width: 899px) {
    .body {
      grid-template-columns: 1fr;
    }
    section {
      border-right: 0;
      border-bottom: 1px solid var(--line);
      overflow: visible;
    }
  }
</style>
