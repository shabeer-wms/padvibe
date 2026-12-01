<script lang="ts">
  import { onDestroy } from 'svelte';
  import { cancelLearn, startLearn } from '../../lib/api';
  import { act } from '../../lib/act';
  import { openSettings } from '../../lib/dialogs';
  import { onMidiLearned, pushNotice, state as appState } from '../../lib/stores';
  import type { LearnTarget } from '../../lib/types';

  interface Props {
    label: string;
    hint: string;
    /** What learn will assign: a pad (index in the active bank) or a fader (index). */
    target: LearnTarget;
    /** Display name of the current assignment, '' when none. */
    assigned: string;
    onclear: () => void;
  }
  let { label, hint, target, assigned, onclear }: Props = $props();

  let learning = $state(false);
  let gone = false;
  const hasDevice = $derived($appState?.midiDevices.some((d) => d.connected) ?? false);

  // The backend assigns the trigger itself and then says which target it was.
  // Keep the promise: if we unmount before listen() resolves, unlisten as soon as it does.
  const unlisten = onMidiLearned((e) => {
    if (!gone && e.target === target.target && e.id === target.id) learning = false;
  }).catch(() => () => {}); // no event bridge (plain browser without the demo): nothing to detach

  onDestroy(() => {
    gone = true;
    unlisten.then((u) => u());
    if (learning) act(cancelLearn()); // never leave the device in learn mode behind a closed dialog
  });

  function start() {
    learning = true;
    startLearn(target).catch((e) => {
      learning = false;
      pushNotice(String(e?.message ?? e));
    });
  }
  function cancel() {
    learning = false;
    act(cancelLearn());
  }
</script>

<div class="d-row">
  <div class="line">
    <div class="grow">
      <div class="d-label">{label}</div>
      <div class="d-hint">{hint}</div>
    </div>
    <div class="d-actions">
      <span class="d-key" class:dim={!learning && !assigned} class:live={learning}>
        {learning ? 'Listening…' : assigned || 'None'}
      </span>
      {#if learning}
        <button class="d-btn small" onclick={cancel}>Cancel</button>
      {:else}
        {#if hasDevice}<button class="d-btn small" onclick={start}>Learn</button>{/if}
        {#if assigned}<button class="d-btn small" onclick={onclear}>Remove</button>{/if}
      {/if}
    </div>
  </div>
  {#if !hasDevice && !learning}
    <div class="d-note">
      No MIDI device connected.
      <button class="d-btn link" onclick={() => openSettings('midi')}>Connect one in Settings → MIDI</button>
    </div>
  {/if}
</div>

<style>
  .line {
    display: flex;
    align-items: center;
    gap: 16px;
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
</style>
