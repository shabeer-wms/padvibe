<script lang="ts">
  import { onMount } from 'svelte';
  import { closeDialog, dialogHost, dialogStack } from '../../lib/dialogs';
  import ConfirmDialog from './ConfirmDialog.svelte';
  import FaderDialog from './FaderDialog.svelte';
  import PadSettings from './PadSettings.svelte';
  import PromptDialog from './PromptDialog.svelte';
  import SettingsDialog from './SettingsDialog.svelte';

  // Toggled as an attribute: Svelte's `inert` binding sets a DOM property, which older webviews lack.
  function inertWhen(node: HTMLElement, covered: boolean) {
    node.toggleAttribute('inert', covered);
    return { update: (c: boolean) => node.toggleAttribute('inert', c) };
  }

  // Until this mounts, prompt() and confirm() fall back to the browser's, which a Tauri webview ignores.
  onMount(() => {
    dialogHost.mounted = true;
    return () => (dialogHost.mounted = false);
  });
</script>

<!-- Every open dialog stays mounted so a prompt on top of Pad settings keeps its tab and edits;
     only the topmost one is interactive. -->
{#each $dialogStack as d, n (d)}
  <div class="layer" use:inertWhen={n < $dialogStack.length - 1}>
    {#if d.kind === 'padSettings'}
      <PadSettings i={d.i} onclose={() => closeDialog(d)} />
    {:else if d.kind === 'fader'}
      <FaderDialog i={d.i} onclose={() => closeDialog(d)} />
    {:else if d.kind === 'settings'}
      <SettingsDialog section={d.section} onclose={() => closeDialog(d)} />
    {:else if d.kind === 'prompt'}
      <PromptDialog req={d} onclose={() => closeDialog(d)} />
    {:else}
      <ConfirmDialog req={d} onclose={() => closeDialog(d)} />
    {/if}
  </div>
{/each}

<style>
  .layer {
    display: contents;
  }
</style>
