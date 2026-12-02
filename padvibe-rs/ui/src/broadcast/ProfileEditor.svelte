<script lang="ts" module>
  import type { StreamKind, StreamProfileInput, StreamProfileView } from '../lib/types';

  export const PRESETS: { kind: StreamKind; label: string; port: number; mount: string; user: string }[] = [
    { kind: 'libretimeMain', label: 'LibreTime main', port: 8001, mount: '/main', user: 'source' },
    { kind: 'libretimeShow', label: 'LibreTime show', port: 8002, mount: '/show', user: '' },
    { kind: 'icecast', label: 'Icecast', port: 8000, mount: '/stream', user: 'source' },
  ];
  export const BITRATES = { mp3: [64, 96, 128, 160, 192, 256, 320], opus: [32, 48, 64, 96, 128, 192, 256] };

  /** A new profile on the LibreTime main preset. */
  export const blankProfile = (): StreamProfileInput => ({
    id: null, name: 'New stream', kind: 'libretimeMain', host: '', port: 8001, mount: '/main', user: 'source', tls: false,
    format: 'mp3', bitrate: 128, sampleRate: 44100, channels: 2, nameTag: 'PadVibe', description: '', genre: '', public: false,
  });

  export const toInput = ({ hasPassword: _, ...p }: StreamProfileView): StreamProfileInput => p;
</script>

<script lang="ts">
  import { streamProfileDelete, streamProfileSave, streamProfileTest } from '../lib/api';
  import { act } from '../lib/act';
  import { confirm } from '../lib/dialogs';

  /** `profile` null edits a new one; `onsaved` gets the saved id, `ondeleted` fires after a delete. */
  let {
    profile,
    locked = false,
    onsaved,
    ondeleted,
  }: {
    profile: StreamProfileView | null;
    /** On air with this profile: changes wait until the stream stops. */
    locked?: boolean;
    onsaved: (id: number) => void;
    ondeleted: () => void;
  } = $props();

  // svelte-ignore state_referenced_locally
  let draft = $state<StreamProfileInput>(profile ? toInput(profile) : blankProfile());
  let password = $state('');
  let test = $state<{ ok: boolean; text: string } | null>(null);
  let testing = $state(false);
  let error = $state('');

  function preset(kind: StreamKind) {
    const p = PRESETS.find((x) => x.kind === kind)!;
    Object.assign(draft, { kind, port: p.port, mount: p.mount, user: p.user });
  }
  function format(f: 'mp3' | 'opus') {
    draft.format = f;
    if (!BITRATES[f].includes(draft.bitrate)) draft.bitrate = 128;
    if (f === 'opus') draft.sampleRate = 48000;
  }
  const pw = () => (password ? password : null);

  async function save() {
    error = '';
    try {
      const id = await streamProfileSave($state.snapshot(draft), pw());
      draft.id = id;
      password = '';
      onsaved(id);
    } catch (e) {
      error = String((e as Error)?.message ?? e);
    }
  }
  async function runTest() {
    testing = true;
    test = null;
    try {
      test = { ok: true, text: await streamProfileTest($state.snapshot(draft), pw()) };
    } catch (e) {
      test = { ok: false, text: String((e as Error)?.message ?? e) };
    } finally {
      testing = false;
    }
  }
  async function remove() {
    if (draft.id == null) return ondeleted();
    const id = draft.id;
    if (await confirm('Delete stream profile', `Delete "${draft.name}"? Its saved password is removed too.`, 'Delete'))
      act(streamProfileDelete(id).then(ondeleted));
  }
</script>

<form class="editor" aria-label="Stream profile" onsubmit={(e) => { e.preventDefault(); void save(); }}>
  <fieldset disabled={locked}>
    <label class="f wide"><span class="d-label">Name</span><input class="d-input" bind:value={draft.name} /></label>

    <div class="f wide">
      <span class="d-label">Preset</span>
      <div class="d-seg small" role="group" aria-label="Preset">
        {#each PRESETS as p (p.kind)}
          <button type="button" aria-pressed={draft.kind === p.kind} onclick={() => preset(p.kind)}>{p.label}</button>
        {/each}
      </div>
    </div>

    <label class="f grow2"><span class="d-label">Server</span><input class="d-input" placeholder="radio.example.org" bind:value={draft.host} /></label>
    <label class="f"><span class="d-label">Port</span><input class="d-input mono" type="number" min="1" max="65535" bind:value={draft.port} /></label>
    <label class="f"><span class="d-label">Mount</span><input class="d-input mono" bind:value={draft.mount} /></label>
    <label class="f"><span class="d-label">User</span><input class="d-input" autocomplete="off" bind:value={draft.user} /></label>
    <label class="f">
      <span class="d-between">
        <span class="d-label">Password</span>
        {#if password}<span class="tag">will replace</span>{:else if profile?.hasPassword}<span class="tag ok" data-testid="pw-saved">saved</span>{/if}
      </span>
      <!-- write-only: the stored password never comes back from the core -->
      <input class="d-input" type="password" autocomplete="new-password" aria-label="Password" placeholder={profile?.hasPassword ? '••••••••' : 'Required'} bind:value={password} />
    </label>

    <div class="f">
      <span class="d-label">Format</span>
      <div class="d-seg small" role="group" aria-label="Format">
        <button type="button" aria-pressed={draft.format === 'mp3'} onclick={() => format('mp3')}>MP3</button>
        <button type="button" aria-pressed={draft.format === 'opus'} onclick={() => format('opus')}>Ogg Opus</button>
      </div>
    </div>
    <label class="f">
      <span class="d-label">Bitrate</span>
      <select class="d-input" bind:value={draft.bitrate}>
        {#each BITRATES[draft.format] as r (r)}<option value={r}>{r} kbps</option>{/each}
      </select>
    </label>
    <div class="f">
      <span class="d-label">Sample rate</span>
      <div class="d-seg small" role="group" aria-label="Sample rate">
        <button type="button" disabled={draft.format === 'opus'} aria-pressed={draft.sampleRate === 44100} onclick={() => (draft.sampleRate = 44100)}>44.1 kHz</button>
        <button type="button" aria-pressed={draft.sampleRate === 48000} onclick={() => (draft.sampleRate = 48000)}>48 kHz</button>
      </div>
    </div>
    <div class="f">
      <span class="d-label">Channels</span>
      <div class="d-seg small" role="group" aria-label="Channels">
        <button type="button" aria-pressed={draft.channels === 1} onclick={() => (draft.channels = 1)}>Mono</button>
        <button type="button" aria-pressed={draft.channels === 2} onclick={() => (draft.channels = 2)}>Stereo</button>
      </div>
    </div>

    <label class="f"><span class="d-label">Stream name</span><input class="d-input" bind:value={draft.nameTag} /></label>
    <label class="f"><span class="d-label">Genre</span><input class="d-input" bind:value={draft.genre} /></label>
    <label class="f wide"><span class="d-label">Description</span><input class="d-input" bind:value={draft.description} /></label>
    <div class="f row">
      <button type="button" class="d-switch" role="switch" aria-label="TLS" aria-checked={draft.tls} onclick={() => (draft.tls = !draft.tls)}></button>
      <span class="d-label">TLS</span>
      <button type="button" class="d-switch" role="switch" aria-label="Public listing" aria-checked={draft.public} onclick={() => (draft.public = !draft.public)}></button>
      <span class="d-label">Public</span>
    </div>
  </fieldset>

  {#if locked}<div class="d-note">On air with this profile: stop the stream to change it.</div>{/if}
  {#if error}<div class="d-err" role="alert">{error}</div>{/if}
  {#if test}<div class="result" class:ok={test.ok} role="status">{test.text}</div>{/if}

  <div class="actions">
    <button type="button" class="d-btn quiet-danger" disabled={locked} onclick={remove}>Delete</button>
    <div class="grow"></div>
    <button type="button" class="d-btn" disabled={testing} onclick={runTest}>{testing ? 'Testing…' : 'Test connection'}</button>
    <button type="submit" class="d-btn primary" disabled={locked}>Save</button>
  </div>
</form>

<style>
  .editor {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  fieldset {
    margin: 0;
    padding: 0;
    border: 0;
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px 12px;
  }
  .f {
    display: flex;
    flex-direction: column;
    gap: 5px;
    min-width: 0;
  }
  .f.wide,
  .f.grow2 {
    grid-column: 1 / -1;
  }
  .f.row {
    flex-direction: row;
    align-items: center;
    gap: 8px;
  }
  .d-input {
    height: 30px;
    font-size: 12.5px;
  }
  .mono {
    font-family: var(--font-mono);
  }
  .tag {
    font-size: 10.5px;
    padding: 0 6px;
    border-radius: 5px;
    border: 1px solid var(--line2);
    color: var(--sec);
  }
  .tag.ok {
    border-color: transparent;
    background: var(--green-soft);
    color: var(--green);
  }
  .result {
    padding: 8px 10px;
    border-radius: var(--r-btn);
    font-size: 12px;
    color: var(--red);
    background: color-mix(in srgb, var(--red) 12%, transparent);
  }
  .result.ok {
    color: var(--green);
    background: var(--green-soft);
  }
  .actions {
    display: flex;
    gap: 8px;
  }
  .grow {
    flex: 1;
  }
</style>
