<script module lang="ts">
  /** Empty turns the webhook off; otherwise an http or https URL with a host. */
  export function validWebhookUrl(raw: string): boolean {
    const v = raw.trim();
    if (v === '') return true;
    if (!/^https?:\/\/[^/?#\s]/i.test(v)) return false;
    try {
      return new URL(v).hostname !== '';
    } catch {
      return false;
    }
  }
</script>

<script lang="ts">
  import { setSetting } from '../../lib/api';
  import { act } from '../../lib/act';
  import { copyText } from '../../lib/clipboard';
  import { isComposing } from '../../lib/keyboard';
  import { state as appState } from '../../lib/stores';

  const ip = $derived($appState?.localIp ?? null);
  const base = $derived(`http://${ip ?? 'localhost'}:9696`);
  const saved = $derived($appState?.settings.remoteEndpointUrl ?? '');
  const everyMs = $derived($appState?.settings.webhookIntervalMs ?? 1000);

  // Seeded once: later snapshots must not overwrite what is being typed.
  // svelte-ignore state_referenced_locally
  let url = $state(saved);
  const ok = $derived(validWebhookUrl(url));
  const dirty = $derived(url.trim() !== saved);

  function save() {
    if (ok && dirty) act(setSetting('remoteEndpointUrl', url.trim()));
  }
</script>

<div class="s-group">
  <div class="s-cap">LOCAL API</div>
  <div class="s-card">
    <div class="s-row">
      <div class="grow">
        <div class="title">State endpoint</div>
        <div class="s-url">{base}/state</div>
      </div>
      <button class="d-btn small" onclick={() => copyText(`${base}/state`)}>Copy</button>
    </div>
    {#each [{ name: 'HTTP API', port: 9696, st: $appState?.http }, { name: 'Timer socket', port: 9697, st: $appState?.timerSocket }] as r (r.port)}
      <div class="s-row tight">
        <span class="s-dot" class:red={r.st?.kind === 'unavailable'}></span>
        <span class="grow">{r.name}</span>
        <span class="s-mono">:{r.port} · {r.st?.kind === 'unavailable' ? 'unavailable' : 'running'}</span>
      </div>
    {/each}
  </div>
  {#if !ip}
    <div class="d-hint">No network address found, so these links only work on this computer.</div>
  {:else}
    <div class="d-hint">Your address on this network: <span class="s-mono">{ip}</span></div>
  {/if}
  <div class="s-warn" role="note">
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3l10 18H2zM12 10v5M12 18h.01" /></svg>
    Open to every device on this network, with no password. Anything on your network can trigger pads.
  </div>
</div>

<div class="s-group">
  <div class="s-cap">WEBHOOK</div>
  <form
    class="s-card s-field"
    onsubmit={(e) => {
      e.preventDefault();
      save();
    }}
  >
    <label class="d-label" for="webhook-url">Send the pad state to this URL {everyMs === 1000 ? 'every second' : `every ${everyMs} ms`}</label>
    <div class="line">
      <input
        id="webhook-url"
        class="d-input"
        aria-label="Webhook URL"
        aria-invalid={!ok}
        placeholder="https://hooks.example.com/padvibe"
        spellcheck="false"
        autocomplete="off"
        bind:value={url}
        onkeydown={(e) => {
          // Enter that commits an IME candidate is not a submit.
          if (e.key === 'Enter' && isComposing(e)) e.preventDefault();
        }}
      />
      <button class="d-btn primary" type="submit" disabled={!ok || !dirty}>Save</button>
    </div>
    {#if ok}
      <div class="d-hint">Leave empty to turn it off. Must start with http:// or https://</div>
    {:else}
      <div class="d-err" role="alert">Enter a full address that starts with http:// or https://</div>
    {/if}
  </form>
</div>

<div class="s-group">
  <div class="s-cap">OBS TIMER OVERLAY</div>
  <div class="s-card">
    <div class="s-row">
      <div class="grow">
        <div class="title">Browser source URL</div>
        <div class="s-url">{base}/overlay/timer</div>
      </div>
      <button class="d-btn small" onclick={() => copyText(`${base}/overlay/timer`)}>Copy</button>
    </div>
  </div>
</div>
