<script lang="ts">
  // The live inputs list (header and strips), used by the Broadcast window and Sound Hardware.
  import { listInputDevices, setInput } from '../lib/api';
  import { act } from '../lib/act';
  import { broadcast, pushNotice } from '../lib/stores';
  import type { InputDeviceView } from '../lib/types';
  import InputStrip from './InputStrip.svelte';

  const b = $derived($broadcast);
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
</script>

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

<style>
  .cap {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.7px;
    color: var(--sec);
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .strips {
    display: flex;
    gap: 10px;
    overflow-x: auto;
    padding-bottom: 4px;
  }
</style>
