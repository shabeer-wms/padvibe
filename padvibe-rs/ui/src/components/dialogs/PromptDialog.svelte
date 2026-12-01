<script lang="ts">
  import { isComposing } from '../../lib/keyboard';
  import { onMount } from 'svelte';
  import type { DialogRequest } from '../../lib/dialogs';
  import Modal from './Modal.svelte';

  let { req, onclose }: { req: Extract<DialogRequest, { kind: 'prompt' }>; onclose: () => void } =
    $props();

  // svelte-ignore state_referenced_locally
  let value = $state(req.value);
  let input: HTMLInputElement;
  const ok = $derived(value.trim() !== '');

  function submit() {
    if (!ok) return;
    req.resolve(value);
    onclose();
  }

  onMount(() => input.select());
</script>

<Modal label={req.title} width={400} {onclose}>
  <div class="d-head"><div class="grow"><div class="d-title" dir="auto">{req.title}</div></div></div>
  <div class="d-body plain">
    <input
      bind:this={input}
      bind:value
      class="d-input"
      dir="auto"
      data-autofocus
      aria-label={req.title}
      onkeydown={(e) => {
        // Enter that commits an IME candidate (Malayalam, Hindi, ...) is not a submit.
        if (e.key === 'Enter' && !isComposing(e)) {
          e.preventDefault();
          submit();
        }
      }}
    />
  </div>
  <div class="d-foot">
    <div class="grow"></div>
    <button class="d-btn" onclick={onclose}>Cancel</button>
    <button class="d-btn primary" disabled={!ok} onclick={submit}>{req.confirmLabel}</button>
  </div>
</Modal>
