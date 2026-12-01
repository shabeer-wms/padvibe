<script lang="ts">
  import { isComposing } from '../../lib/keyboard';
  import { deleteFader, renameFader, setFaderMidi } from '../../lib/api';
  import { act } from '../../lib/act';
  import { confirm, openPadSettings } from '../../lib/dialogs';
  import { state as appState } from '../../lib/stores';
  import MidiLearn from './MidiLearn.svelte';
  import Modal from './Modal.svelte';

  /** `i` is the fader's index in `faders`. */
  let { i, onclose }: { i: number; onclose: () => void } = $props();

  // Follow the fader by id: another delete may shift the indices while this is open.
  // svelte-ignore state_referenced_locally
  const id = $appState?.faders[i]?.id;
  const idx = $derived($appState?.faders.findIndex((f) => f.id === id) ?? -1);
  const f = $derived($appState?.faders[idx]);
  $effect(() => {
    if (!f) onclose();
  });

  const bank = $derived($appState?.banks[$appState.activeBank]);
  const linked = $derived(
    bank?.pads.flatMap((p, n) => (p.faderId === id && p.state !== 'empty' ? [{ n, name: p.name }] : [])) ?? [],
  );

  // Enter and the blur that follows it both land here; the state event that updates f.name is async.
  let sent = '';
  function rename(value: string) {
    const name = value.trim();
    if (f && name && name !== f.name && name !== sent) {
      sent = name;
      act(renameFader(f.id, name));
    }
  }

  async function remove() {
    if (!f) return;
    const gone = f;
    if (await confirm('Delete fader', `Delete "${gone.name}"? Pads linked to it will be unlinked.`)) {
      act(deleteFader(gone.id));
      onclose();
    }
  }
</script>

<Modal label="Fader settings" width={480} {onclose}>
  {#if f}
    <div class="d-head">
      <div class="grow">
        <div class="d-title" dir="auto">{f.name}</div>
        <div class="d-sub">Mixer fader · {Math.round(f.volume * 100)}%</div>
      </div>
      <button class="d-x" aria-label="Close" onclick={onclose}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18" /></svg>
      </button>
    </div>

    <div class="d-body">
      <div class="d-row">
        <label class="d-label spaced" for="fader-name">Name</label>
        <input
          id="fader-name"
          class="d-input"
          dir="auto"
          aria-label="Fader name"
          value={f.name}
          onkeydown={(e) => {
            if (e.key === 'Enter' && !isComposing(e)) rename(e.currentTarget.value);
          }}
          oninput={() => (sent = '')}
          onblur={(e) => rename(e.currentTarget.value)}
        />
      </div>

      <MidiLearn
        label="MIDI control"
        hint="Move a knob or fader on your controller."
        target={{ target: 'fader', id: idx }}
        assigned={f.midiCc != null ? `CC${f.midiCc}` : ''}
        onclear={() => act(setFaderMidi(f.id, null))}
      />

      <div class="d-row">
        <div class="d-label spaced">Pads on this fader in <span dir="auto">{bank?.name}</span></div>
        {#if linked.length}
          <div class="d-chips" role="group" aria-label="Linked pads">
            {#each linked as l (l.n)}
              <button class="d-chip" dir="auto" title="Pad {l.n + 1} settings" onclick={() => openPadSettings(l.n)}>{l.name}</button>
            {/each}
          </div>
        {:else}
          <div class="d-hint">No pads in this bank use this fader.</div>
        {/if}
      </div>
    </div>

    <div class="d-foot">
      <button class="d-btn quiet-danger" onclick={remove}>Delete fader</button>
      <div class="grow"></div>
      <button class="d-btn primary" data-autofocus onclick={onclose}>Done</button>
    </div>
  {/if}
</Modal>

<style>
  .grow {
    flex: 1;
    min-width: 0;
  }
</style>
