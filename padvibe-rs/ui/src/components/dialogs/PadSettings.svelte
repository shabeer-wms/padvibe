<script lang="ts">
  import { onDestroy } from 'svelte';
  import {
    addFader, assignPadFader, clearPad, restartPad, seekPad, setPadBackground, setPadFilter,
    setPadLooping, setPadMidi, setPadOutput, setPadShortcut, skipPad, stopPad, updatePadVolume,
  } from '../../lib/api';
  import { act } from '../../lib/act';
  import { confirm, prompt } from '../../lib/dialogs';
  import {
    formatHz, hzToPos, midiTriggerName, posToHz, shortcutFromEvent,
  } from '../../lib/dialogUtils';
  import { formatTime } from '../../lib/format';
  import { throttleFrame } from '../../lib/throttle';
  import { state as appState, transport } from '../../lib/stores';
  import { padHue } from '../../lib/theme';
  import type { FilterType } from '../../lib/types';
  import MidiLearn from './MidiLearn.svelte';
  import Modal from './Modal.svelte';

  /** `i` is the pad's index in the active bank. */
  let { i, onclose }: { i: number; onclose: () => void } = $props();

  type Tab = 'playback' | 'triggers' | 'output';
  const TABS: [Tab, string][] = [
    ['playback', 'Playback'],
    ['triggers', 'Triggers'],
    ['output', 'Output'],
  ];
  const FILTERS: [FilterType, string][] = [
    ['none', 'Off'],
    ['lowpass', 'Low-pass'],
    ['highpass', 'High-pass'],
  ];
  const MAX_HZ = 20000;

  let tab = $state<Tab>('playback');

  // The dialog belongs to this pad in this bank: if either goes away, so does the dialog.
  const bankId = $appState?.banks[$appState.activeBank]?.id;
  const bank = $derived($appState?.banks[$appState.activeBank]);
  const p = $derived(bank?.id === bankId ? bank?.pads[i] : undefined);
  $effect(() => {
    if (!p) onclose();
  });

  const faders = $derived($appState?.faders ?? []);
  const fader = $derived(faders.find((f) => f.id === p?.faderId));
  const live = $derived($transport?.pads[i] ?? p);
  const empty = $derived(p?.state === 'empty');
  const fileName = $derived(p?.path?.split(/[\\/]/).pop() ?? '');

  // ---- playback ----
  // Dragging fires input far faster than the audio thread needs; one IPC per frame, last value on release.
  const sendVolume = throttleFrame((v: number) => act(updatePadVolume(i, v)));
  const sendFilter = throttleFrame((type: FilterType, hz: number) => act(setPadFilter(i, type, hz)));
  onDestroy(() => {
    sendVolume.flush();
    sendFilter.flush();
  });

  let volumeDraft = $state<number | null>(null);
  const volume = $derived(volumeDraft ?? p?.volume ?? 1);
  let scrub = $state<number | null>(null);
  const progress = $derived(
    live && live.durationSeconds > 0 ? Math.min(1, live.positionSeconds / live.durationSeconds) : 0,
  );

  function newFader() {
    prompt('New fader', '', 'Add').then((value) => {
      const name = value?.trim();
      if (name) act(addFader(name).then((id) => assignPadFader(i, id)));
    });
  }

  let freqDraft = $state<number | null>(null);
  const hz = $derived(freqDraft ?? p?.filterFrequency ?? MAX_HZ);

  // ---- triggers ----
  let capturing = $state(false);
  let keyError = $state('');

  function setKey(key: string | null) {
    keyError = '';
    setPadShortcut(i, key).catch((e) => (keyError = String(e?.message ?? e)));
  }

  // While capturing, keys are read before anything else sees them (Esc must not close the dialog).
  $effect(() => {
    if (!capturing) return;
    const onkey = (e: KeyboardEvent) => {
      const r = shortcutFromEvent(e);
      if (r.type === 'cancel' && e.key === 'Tab') {
        capturing = false; // focus moves on as usual
        return;
      }
      e.stopPropagation();
      if (r.type === 'ignore') return;
      e.preventDefault();
      capturing = false;
      if (r.type === 'key') setKey(r.key);
      else if (r.type === 'error') keyError = r.message;
    };
    const onpointer = (e: PointerEvent) => {
      if (!(e.target as Element).closest?.('[data-capture]')) capturing = false;
    };
    window.addEventListener('keydown', onkey, true);
    window.addEventListener('pointerdown', onpointer, true);
    return () => {
      window.removeEventListener('keydown', onkey, true);
      window.removeEventListener('pointerdown', onpointer, true);
    };
  });

  // ---- output ----
  const devices = $derived($appState?.audioDevices ?? []);
  const globalName = $derived(
    $appState?.settings.selectedAudioDeviceName ?? devices.find((d) => d.isSelected)?.name ?? null,
  );
  // The device this pad actually plays on: its own, else the global one, else the system default.
  const device = $derived(
    devices.find((d) => d.name === (p?.deviceName ?? globalName)) ??
      devices.find((d) => d.isSelected) ??
      devices.find((d) => d.isDefault),
  );
  const channelCount = $derived(device?.channels ?? 2);
  const missingDevice = $derived(
    p?.deviceName && !devices.some((d) => d.name === p.deviceName) ? p.deviceName : null,
  );

  function pickDevice(name: string | null) {
    if (name !== (p?.deviceName ?? null)) act(setPadOutput(i, name, null));
  }
  function toggleChannel(c: number) {
    const cur = p?.outputChannels;
    const next = !cur ? [c] : cur.includes(c) ? cur.filter((x) => x !== c) : [...cur, c];
    act(setPadOutput(i, p?.deviceName ?? null, next.length ? next : null));
  }

  // ---- footer ----
  async function clear() {
    if (!p) return;
    if (await confirm('Clear pad', `Remove "${p.name}" from this pad?`, 'Clear')) {
      act(clearPad(i));
      onclose();
    }
  }

  /** Playback and output back to their defaults; the key and MIDI trigger are left alone. */
  function reset() {
    if (!p) return;
    if (p.volume !== 1) act(updatePadVolume(i, 1));
    if (p.isLooping) act(setPadLooping(i, false));
    if (p.isBackground) act(setPadBackground(i, false));
    if (p.faderId) act(assignPadFader(i, null));
    if (p.deviceName || p.outputChannels) act(setPadOutput(i, null, null));
    if (p.filterType !== 'none' || p.filterFrequency !== MAX_HZ) act(setPadFilter(i, 'none', MAX_HZ));
  }
</script>

{#snippet toggle(label: string, hint: string, on: boolean, change: (v: boolean) => void)}
  <div class="d-row inline">
    <div class="grow">
      <div class="d-label">{label}</div>
      <div class="d-hint">{hint}</div>
    </div>
    <button
      class="d-switch"
      role="switch"
      aria-label={label}
      aria-checked={on}
      onclick={() => change(!on)}
    ></button>
  </div>
{/snippet}

<Modal label="Pad settings" width={560} {onclose}>
  {#if p}
    <div class="d-head" style:--h={padHue(p.color ?? i)}>
      <span class="d-dot"></span>
      <div class="grow">
        <div class="d-title" dir="auto">{empty ? 'Empty pad' : p.name}</div>
        <div class="d-sub">
          {#if fileName}<span class="d-mono" dir="auto">{fileName}</span> · {formatTime(p.durationSeconds)} · {/if}Pad {i + 1} · <span dir="auto">{bank?.name}</span>
        </div>
      </div>
      <button class="d-x" aria-label="Close" onclick={onclose}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18" /></svg>
      </button>
    </div>

    <div class="d-tabs">
      <div class="d-seg" role="tablist" aria-label="Pad settings sections">
        {#each TABS as [id, label] (id)}
          <button
            role="tab"
            aria-selected={tab === id}
            data-autofocus={tab === id || undefined}
            onclick={() => {
              tab = id;
              capturing = false;
            }}>{label}</button
          >
        {/each}
      </div>
    </div>

    <div class="d-body" role="tabpanel">
      {#if tab === 'playback'}
        {#if !empty}
          <div class="d-row transport">
            <button class="d-btn small icon" aria-label="Restart" onclick={() => act(restartPad(i))}>
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 5v14M20 5L9 12l11 7z" /></svg>
            </button>
            <button class="d-btn small" aria-label="Back 5 seconds" onclick={() => act(skipPad(i, -5))}>−5s</button>
            <button class="d-btn small" aria-label="Forward 5 seconds" onclick={() => act(skipPad(i, 5))}>+5s</button>
            <button class="d-btn small icon" aria-label="Stop" onclick={() => act(stopPad(i))}>
              <svg width="12" height="12" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="5" y="5" width="14" height="14" rx="2" /></svg>
            </button>
            <input
              class="d-range"
              type="range"
              min="0"
              max="1000"
              aria-label="Seek"
              style:--p="{(scrub ?? Math.round(progress * 1000)) / 10}%"
              value={scrub ?? Math.round(progress * 1000)}
              oninput={(e) => (scrub = Number(e.currentTarget.value))}
              onchange={(e) => {
                act(seekPad(i, Number(e.currentTarget.value) / 1000));
                scrub = null;
              }}
            />
            <span class="d-val time">{formatTime(live?.positionSeconds ?? 0)} / {formatTime(p.durationSeconds)}</span>
          </div>
        {/if}

        <div class="d-row">
          <div class="d-between">
            <span class="d-label">Volume</span>
            <span class="d-val">{Math.round(volume * 100)}%</span>
          </div>
          <input
            class="d-range"
            type="range"
            min="0"
            max="100"
            aria-label="Volume"
            style:--p="{Math.round(volume * 100)}%"
            value={Math.round(volume * 100)}
            oninput={(e) => {
              volumeDraft = Number(e.currentTarget.value) / 100;
              sendVolume(volumeDraft);
            }}
            onchange={() => {
              sendVolume.flush();
              volumeDraft = null;
            }}
          />
          {#if fader}
            <div class="d-note">
              Linked to the <span dir="auto">{fader.name}</span> fader. Moving the fader overwrites this value.
            </div>
          {/if}
        </div>

        {@render toggle('Loop', 'Repeat until stopped', p.isLooping, (v) => act(setPadLooping(i, v)))}
        {@render toggle('Background pad', 'Excluded from the API state and the master timer', p.isBackground, (v) =>
          act(setPadBackground(i, v)),
        )}

        <div class="d-row">
          <div class="d-label spaced">Mixer fader</div>
          <div class="d-chips" role="group" aria-label="Mixer fader">
            <button class="d-chip dim" aria-pressed={!p.faderId} onclick={() => act(assignPadFader(i, null))}>None</button>
            {#each faders as f (f.id)}
              <button class="d-chip" dir="auto" aria-pressed={p.faderId === f.id} onclick={() => act(assignPadFader(i, f.id))}>{f.name}</button>
            {/each}
            <button class="d-chip dashed" onclick={newFader}>+ New fader</button>
          </div>
        </div>

        <div class="d-row">
          <div class="d-label spaced">Filter</div>
          <div class="filter">
            <div class="d-seg small" role="group" aria-label="Filter type">
              {#each FILTERS as [type, label] (type)}
                <button aria-pressed={p.filterType === type} onclick={() => act(setPadFilter(i, type, p.filterFrequency))}>{label}</button>
              {/each}
            </div>
            <input
              class="d-range"
              type="range"
              min="0"
              max="1000"
              aria-label="Filter frequency"
              disabled={p.filterType === 'none'}
              style:--p="{hzToPos(hz) / 10}%"
              value={hzToPos(hz)}
              oninput={(e) => {
                freqDraft = posToHz(Number(e.currentTarget.value));
                sendFilter(p.filterType, freqDraft);
              }}
              onchange={() => {
                sendFilter.flush();
                freqDraft = null;
              }}
            />
            <span class="d-val freq">{formatHz(hz)}</span>
          </div>
        </div>
      {:else if tab === 'triggers'}
        <div class="d-row">
          <div class="line">
            <div class="grow">
              <div class="d-label">Keyboard shortcut</div>
              <div class="d-hint">Plays or pauses this pad. Shift + key stops it.</div>
            </div>
            <div class="d-actions">
              <span class="d-key" class:dim={!p.keyboardShortcut && !capturing} class:live={capturing}>{capturing ? '…' : p.keyboardShortcut ? p.keyboardShortcut.toUpperCase() : 'None'}</span>
              <button
                class="d-btn small"
                data-capture
                onclick={() => {
                  keyError = '';
                  capturing = !capturing;
                }}>{capturing ? 'Press a key…' : 'Set key'}</button
              >
              {#if p.keyboardShortcut && !capturing}
                <button class="d-btn small" onclick={() => setKey(null)}>Clear</button>
              {/if}
            </div>
          </div>
          {#if capturing}<div class="d-note">Esc cancels.</div>{/if}
          {#if keyError}<div class="d-err" role="alert">{keyError}</div>{/if}
        </div>

        <MidiLearn
          label="MIDI trigger"
          hint="Press a pad or key on your controller."
          target={{ target: 'pad', id: i }}
          assigned={midiTriggerName(p.midiNote)}
          onclear={() => act(setPadMidi(i, null))}
        />
      {:else}
        <div class="d-row">
          <div class="d-label spaced">Output device</div>
          <div class="d-list" role="group" aria-label="Output device">
            <button class="d-opt" aria-pressed={!p.deviceName} onclick={() => pickDevice(null)}>
              <span class="name">Default</span>
              {#if globalName}<span class="meta" dir="auto">{globalName}</span>{/if}
            </button>
            {#each devices as d (d.id)}
              <button class="d-opt" aria-pressed={p.deviceName === d.name} onclick={() => pickDevice(d.name)}>
                <span class="name" dir="auto">{d.name}</span>
                <span class="meta">{d.channels} ch</span>
              </button>
            {/each}
            {#if missingDevice}
              <button class="d-opt" aria-pressed="true" onclick={() => pickDevice(missingDevice)}>
                <span class="name" dir="auto">{missingDevice}</span>
                <span class="meta">unavailable</span>
              </button>
            {/if}
          </div>
        </div>

        {#if channelCount > 2}
          <div class="d-row">
            <div class="d-label spaced">Output channels</div>
            <div class="d-chips" role="group" aria-label="Output channels">
              <button class="d-chip" aria-pressed={!p.outputChannels} onclick={() => act(setPadOutput(i, p.deviceName, null))}>Stereo 1+2</button>
              {#each { length: channelCount } as _, c}
                <button class="d-chip num" aria-pressed={p.outputChannels?.includes(c) ?? false} onclick={() => toggleChannel(c)}>{c + 1}</button>
              {/each}
            </div>
            <div class="d-note">Pick channels in order: the first gets the left side of the sound, the second the right.</div>
          </div>
        {/if}
      {/if}
    </div>

    <div class="d-foot">
      <button class="d-btn quiet-danger" disabled={empty} onclick={clear}>Clear pad</button>
      <div class="grow"></div>
      <button class="d-btn" title="Volume, loop, background, fader, output and filter back to defaults" onclick={reset}>Reset</button>
      <button class="d-btn primary" onclick={onclose}>Done</button>
    </div>
  {/if}
</Modal>

<style>
  .grow {
    flex: 1;
    min-width: 0;
  }
  .line {
    display: flex;
    align-items: center;
    gap: 16px;
  }
  .transport {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .transport .d-range {
    flex: 1;
    min-width: 60px;
    margin: 0 6px;
  }
  .d-btn.icon {
    width: 32px;
    padding: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .time {
    flex: none;
    min-width: 76px;
    text-align: end;
  }
  .filter {
    display: flex;
    align-items: center;
    gap: 14px;
  }
  .filter .d-range {
    flex: 1;
    min-width: 60px;
  }
  .freq {
    width: 64px;
    flex: none;
    text-align: end;
  }
</style>
