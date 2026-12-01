<script lang="ts">
  import type { DialogRequest } from '../../lib/dialogs';
  import Modal from './Modal.svelte';

  let { req, onclose }: { req: Extract<DialogRequest, { kind: 'confirm' }>; onclose: () => void } =
    $props();

  function confirmIt() {
    req.resolve(true);
    onclose();
  }
</script>

<Modal label={req.title} width={400} {onclose}>
  <div class="d-head"><div class="grow"><div class="d-title" dir="auto">{req.title}</div></div></div>
  <div class="d-body plain">
    <p class="message" dir="auto">{req.message}</p>
  </div>
  <div class="d-foot">
    <div class="grow"></div>
    <!-- a destructive action starts on Cancel so a stray Enter cannot delete -->
    <button class="d-btn" data-autofocus={req.danger || undefined} onclick={onclose}>Cancel</button>
    <button
      class="d-btn {req.danger ? 'danger' : 'primary'}"
      data-autofocus={req.danger ? undefined : true}
      onclick={confirmIt}>{req.confirmLabel}</button
    >
  </div>
</Modal>

<style>
  .message {
    margin: 0;
    line-height: 1.5;
    color: var(--sec);
    overflow-wrap: anywhere;
  }
</style>
