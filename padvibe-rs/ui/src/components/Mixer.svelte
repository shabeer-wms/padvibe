<script lang="ts">
  import { addFader, updateFaderVolume, updateMasterVolume } from '../lib/api';
  import { act } from '../lib/act';
  import { openFader, prompt } from '../lib/dialogs';
  import { levels, state as appState, transport } from '../lib/stores';
  import ChannelStrip from './ChannelStrip.svelte';

  let { open = false }: { open?: boolean } = $props();

  const faders = $derived($appState?.faders ?? []);
  const bank = $derived($appState?.banks[$appState.activeBank]);

  // The engine reports only the master bus, which is already post-fader. A fader's meter
  // follows it while one of its pads is playing (the fader's gain is not applied again),
  // as an approximation until the core reports per-fader levels. `transport.pads` is only
  // index-aligned with the bank when the lengths agree (as in PadGrid).
  const live = $derived(
    new Set(
      $transport?.pads.length === bank?.pads.length
        ? bank?.pads.flatMap((p, i) =>
            p.faderId && $transport?.pads[i]?.state === 'playing' ? [p.faderId] : [],
          )
        : [],
    ),
  );

  const peakDb = $derived.by(() => {
    const p = Math.max($levels?.peakL ?? 0, $levels?.peakR ?? 0);
    return p > 0 ? `${(20 * Math.log10(p)).toFixed(1)} dB` : '−∞ dB';
  });

  async function newFader() {
    const name = (await prompt('New fader', '', 'Add'))?.trim();
    if (name) act(addFader(name));
  }
</script>

<aside class:open aria-label="Mixer">
  <div class="head">
    <div class="title">MIXER</div>
    <button class="add" onclick={newFader}>+ Fader</button>
  </div>

  <div class="strips">
    {#each faders as f, i (f.id)}
      <ChannelStrip
        name={f.name}
        volume={f.volume}
        cc={f.midiCc != null ? `CC${f.midiCc} · Ch1` : ''}
        meters={[{ channel: 'max', scale: live.has(f.id) ? 1 : 0 }]}
        onvolume={(v) => act(updateFaderVolume(i, v))}
        onname={() => openFader(i)}
      />
    {/each}
    <ChannelStrip
      name="Master"
      master
      volume={$appState?.masterVolume ?? 1}
      meters={[{ channel: 'l' }, { channel: 'r' }]}
      onvolume={(v) => act(updateMasterVolume(v))}
    />
  </div>

  <div class="grow"></div>
  <div class="readout">
    <div><span>Active voices</span><b>{$transport?.activeVoices ?? 0}</b></div>
    <div><span>Master peak</span><b>{peakDb}</b></div>
  </div>
</aside>

<style>
  aside {
    width: 320px;
    flex: none;
    box-sizing: border-box;
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 14px;
    overflow-y: auto;
    background: var(--surface);
    border-left: 1px solid var(--line);
  }
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .title {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.7px;
    color: var(--sec);
  }
  .add {
    height: 26px;
    padding: 0 10px;
    border-radius: 7px;
    border: 1px solid var(--line2);
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 12px;
    font-weight: 500;
    cursor: pointer;
  }
  .add:hover {
    border-color: var(--accent);
  }
  .strips {
    display: flex;
    gap: 2px;
    justify-content: space-between;
    overflow-x: auto;
  }
  .grow {
    flex: 1;
  }
  .readout {
    border-radius: 10px;
    border: 1px solid var(--line);
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 12px;
    color: var(--sec);
  }
  .readout div {
    display: flex;
    justify-content: space-between;
  }
  .readout b {
    font-family: var(--font-mono);
    font-weight: 400;
    color: var(--text);
  }

  /* Below 900 px the mixer is a drawer over the pad grid, toggled from the top bar. */
  @media (max-width: 899px) {
    aside {
      position: absolute;
      top: 0;
      right: 0;
      bottom: 0;
      z-index: 20;
      transform: translateX(100%);
      /* closed: out of the tab order and the accessibility tree once the slide ends */
      visibility: hidden;
      transition: transform 0.18s ease, visibility 0s 0.18s;
    }
    aside.open {
      transform: none;
      visibility: visible;
      transition: transform 0.18s ease;
    }
  }
</style>
