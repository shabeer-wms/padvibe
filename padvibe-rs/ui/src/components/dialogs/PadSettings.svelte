<script lang="ts">
  import { onDestroy } from 'svelte';
  import {
    addFader, assignPadFader, clearPad, detectPadTrim, restartPad, seekPad, setPadBackground,
    setPadChoke, setPadColor, setPadFades, setPadFilter, setPadFollow, setPadKind, setPadLooping,
    setPadMidi, setPadOutput, setPadPlayMode, setPadProgram, setPadShortcut, setPadTrim, skipPad, stopPad,
    updatePadVolume,
  } from '../../lib/api';
  import { act } from '../../lib/act';
  import { confirm, prompt } from '../../lib/dialogs';
  import {
    formatHz, hzToPos, midiTriggerName, posToHz, shortcutFromEvent,
  } from '../../lib/dialogUtils';
  import { formatTime } from '../../lib/format';
  import { throttleFrame } from '../../lib/throttle';
  import { state as appState, transport } from '../../lib/stores';
  import { DEFAULT_PAD_COLOR, hexToArgb, padColor, paletteEntries } from '../../lib/theme';
  import { WaveformCache } from '../../lib/waveforms';
  import type { FilterType, PadKind, PlayMode } from '../../lib/types';
  import TrimEditor from './TrimEditor.svelte';
  import VolumeSlider from '../VolumeSlider.svelte';
  import MidiLearn from './MidiLearn.svelte';
  import Modal from './Modal.svelte';

  /** `i` is the pad's index in the active bank. */
  let { i, onclose }: { i: number; onclose: () => void } = $props();

  type Tab = 'playback' | 'cue' | 'triggers' | 'output';
  const TABS: [Tab, string][] = [
    ['playback', 'Playback'],
    ['cue', 'Cue'],
    ['triggers', 'Triggers'],
    ['output', 'Output'],
  ];
  const MODES: [PlayMode, string, string][] = [
    ['toggle', 'Toggle', 'A trigger while playing pauses; the next resumes.'],
    ['restart', 'Restart', 'A trigger while playing starts it again from the start.'],
    ['stop', 'Stop', 'A trigger while playing stops it (with the fade-out).'],
    ['ignore', 'Ignore', 'Triggers while playing do nothing.'],
    ['hold', 'Hold', 'Plays while the key, mouse button or MIDI note is held.'],
  ];
  const KINDS: [PadKind, string][] = [
    ['sample', 'Sample'],
    ['stopAll', 'Stop all'],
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
  const sendFilter = throttleFrame((type: FilterType, hz: number) => act(setPadFilter(i, type, hz)));
  onDestroy(() => {
    sendFilter.flush();
  });

  // what the volume sliders draw (the dragged value while dragging), for the percent labels
  let volume = $state(1);
  let airVolume = $state(1);
  const toAir = $derived(p?.sendProgram ?? true);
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

  // ---- cue ----
  const fadeIn = $derived(p?.fadeInMs ?? 0);
  const fadeOut = $derived(p?.fadeOutMs ?? 0);
  function fades(which: 'in' | 'out', raw: string) {
    const v = Math.min(10000, Math.max(0, Math.round(Number(raw) || 0)));
    act(which === 'in' ? setPadFades(i, v, fadeOut) : setPadFades(i, fadeIn, v));
  }
  const trimPeaks = new WaveformCache();
  let peaks = $state<number[] | null>(null);
  const path = $derived(p?.path ?? null);
  $effect(() => {
    peaks = null;
    if (!path) return;
    let live = true;
    trimPeaks.get(path).then((v) => live && (peaks = v));
    return () => {
      live = false;
    };
  });
  // The snapshot has no file length; the end of the region (or start + duration) is the best guess.
  const fileLength = $derived(p ? Math.max(p.trimEnd ?? 0, p.trimStart + p.durationSeconds) : 0);
  let detecting = $state<'start' | 'end' | null>(null);
  /** The core detects both ends at once; the button that was not asked for puts its value back. */
  async function detect(which: 'start' | 'end') {
    if (!p || detecting) return;
    const before = { start: p.trimStart, end: p.trimEnd };
    detecting = which;
    try {
      const { start: s0, end: e0 } = await detectPadTrim(i);
      if (which === 'start' && e0 !== before.end) await setPadTrim(i, s0, before.end);
      if (which === 'end' && s0 !== before.start) await setPadTrim(i, before.start, e0);
    } catch (e) {
      act(Promise.reject(e));
    } finally {
      detecting = null;
    }
  }
  const explicitColor = $derived(p?.color != null && p.color !== DEFAULT_PAD_COLOR);
  const fill = $derived(padColor(p?.color ?? null, i));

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
    if (!toAir || (p.programVolume ?? 1) !== 1) act(setPadProgram(i, true, 1));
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
    <div class="d-head">
      <span class="d-dot" style:background={fill}></span>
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
          <VolumeSlider label="{p.name || 'Pad'} volume" value={p.volume} onvolume={(v) => act(updatePadVolume(i, v))} bind:shown={volume} />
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
      {:else if tab === 'cue'}
        <div class="d-row">
          <div class="d-label spaced">Pad type</div>
          <div class="d-seg small" role="group" aria-label="Pad type">
            {#each KINDS as [kind, label] (kind)}
              <button aria-pressed={p.kind === kind} onclick={() => p.kind !== kind && act(setPadKind(i, kind))}>{label}</button>
            {/each}
          </div>
          {#if p.kind === 'stopAll'}<div class="d-note">Fades out everything that plays. A Stop all pad has no file.</div>{/if}
        </div>

        {#if p.kind === 'sample'}
          <div class="d-row">
            <div class="d-label spaced">Play mode</div>
            <div class="d-seg small" role="group" aria-label="Play mode">
              {#each MODES as [mode, label] (mode)}
                <button aria-pressed={p.playMode === mode} onclick={() => act(setPadPlayMode(i, mode))}>{label}</button>
              {/each}
            </div>
            <div class="d-hint">{MODES.find((m) => m[0] === p.playMode)?.[2]} Shift + click always restarts.</div>
          </div>

          <div class="d-row pair">
            <label class="field">
              <span class="d-label">Fade in</span>
              <input class="d-input num" type="number" min="0" max="10000" step="10" aria-label="Fade in (ms)" value={fadeIn} onchange={(e) => fades('in', e.currentTarget.value)} />
              <span class="d-val">ms</span>
            </label>
            <label class="field">
              <span class="d-label">Fade out</span>
              <input class="d-input num" type="number" min="0" max="10000" step="10" aria-label="Fade out (ms)" value={fadeOut} onchange={(e) => fades('out', e.currentTarget.value)} />
              <span class="d-val">ms</span>
            </label>
          </div>

          <div class="d-row">
            <div class="d-label spaced">Choke group</div>
            <div class="d-seg small" role="group" aria-label="Choke group">
              <button aria-pressed={p.chokeGroup == null} onclick={() => act(setPadChoke(i, null))}>None</button>
              {#each [1, 2, 3, 4, 5, 6, 7, 8] as g (g)}
                <button aria-pressed={p.chokeGroup === g} onclick={() => act(setPadChoke(i, g))}>{g}</button>
              {/each}
            </div>
            <div class="d-hint">Starting this pad fades out the other playing pads of its group.</div>
          </div>

          {@render toggle('Follow next', 'When it ends by itself, the next pad in the bank starts', p.followNext, (v) =>
            act(setPadFollow(i, v)),
          )}

          {#if !empty}
            <div class="d-row">
              <div class="d-between">
                <span class="d-label">Trim</span>
                <span class="d-actions">
                  <button class="d-btn small" disabled={!!detecting} onclick={() => detect('start')}>{detecting === 'start' ? 'Detecting…' : 'Detect start'}</button>
                  <button class="d-btn small" disabled={!!detecting} onclick={() => detect('end')}>{detecting === 'end' ? 'Detecting…' : 'Detect end'}</button>
                </span>
              </div>
              <TrimEditor
                {peaks}
                length={fileLength}
                start={p.trimStart}
                end={p.trimEnd}
                color={fill}
                onchange={(s0, e0) => act(setPadTrim(i, s0, e0))}
              />
            </div>
          {/if}
        {/if}

        <div class="d-row">
          <div class="d-label spaced">Colour</div>
          <div class="d-chips colours" role="group" aria-label="Pad colour">
            <button class="d-chip dim" aria-pressed={!explicitColor} onclick={() => act(setPadColor(i, null))}>Default</button>
            {#each paletteEntries as c (c.hex)}
              <button class="swatch" title={c.name} aria-label={c.name} aria-pressed={explicitColor && fill === c.hex} style:background={c.hex} onclick={() => act(setPadColor(i, c.argb))}></button>
            {/each}
            <input class="picker" type="color" aria-label="Custom colour" value={fill} onchange={(e) => act(setPadColor(i, hexToArgb(e.currentTarget.value)))} />
          </div>
        </div>
      {:else if tab === 'triggers'}
        <div class="d-row">
          <div class="line">
            <div class="grow">
              <div class="d-label">Keyboard shortcut</div>
              <div class="d-hint">Triggers this pad (see Cue → Play mode). Shift + key restarts it.</div>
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
        {@render toggle('To air', 'Sends this pad to the Program mix that streams on air', toAir, (v) =>
          act(setPadProgram(i, v, p.programVolume ?? 1)),
        )}
        <div class="d-row">
          <div class="d-between">
            <span class="d-label">Air volume</span>
            <span class="d-val">{Math.round(airVolume * 100)}%</span>
          </div>
          <VolumeSlider label="{p.name || 'Pad'} air volume" value={p.programVolume ?? 1} onvolume={(v) => act(setPadProgram(i, toAir, v))} bind:shown={airVolume} />
        </div>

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
  .pair {
    display: flex;
    gap: 16px;
  }
  .field {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .num {
    width: 90px;
    height: 30px;
    font-family: var(--font-mono);
    font-size: 12px;
  }
  .colours {
    align-items: center;
  }
  .swatch {
    width: 22px;
    height: 22px;
    padding: 0;
    border: 2px solid transparent;
    border-radius: 6px;
    cursor: pointer;
  }
  .swatch[aria-pressed='true'] {
    border-color: var(--text);
  }
  .swatch:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .picker {
    width: 30px;
    height: 24px;
    padding: 0;
    border: 1px solid var(--line2);
    border-radius: 6px;
    background: transparent;
    cursor: pointer;
  }
  .freq {
    width: 64px;
    flex: none;
    text-align: end;
  }
</style>
