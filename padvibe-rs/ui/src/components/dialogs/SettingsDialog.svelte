<script lang="ts">
  import type { SettingsSection } from '../../lib/dialogs';
  import Modal from './Modal.svelte';

  // Placeholder: Task 21 replaces this file with the real Settings dialog.
  // Contract kept by DialogHost: `section` is the rail section to open on, `onclose` closes it.
  let { section, onclose }: { section: SettingsSection; onclose: () => void } = $props();
</script>

<Modal label="Settings" width={560} {onclose}>
  <div class="d-head">
    <div class="grow"><div class="d-title">Settings</div></div>
    <button class="d-x" aria-label="Close" onclick={onclose}>
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18" /></svg>
    </button>
  </div>
  <div class="d-body plain">
    <div class="d-hint">The {section} settings are not available yet.</div>
  </div>
</Modal>
