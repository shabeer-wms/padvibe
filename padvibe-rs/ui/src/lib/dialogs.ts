// Entry points for the dialogs built in the next tasks (pad settings, fader,
// settings, prompts). Components only call these; the dialog host renders `dialogStack`.
import { invoke } from '@tauri-apps/api/core';
import { derived, writable } from 'svelte/store';

export type SettingsSection = 'general' | 'audio' | 'midi' | 'integrations' | 'diagnostics';

export type DialogRequest =
  | { kind: 'padSettings'; i: number }
  | { kind: 'fader'; i: number }
  | { kind: 'settings'; section: SettingsSection }
  | {
      kind: 'prompt';
      title: string;
      value: string;
      confirmLabel: string;
      resolve: (v: string | null) => void;
    }
  | {
      kind: 'confirm';
      title: string;
      message: string;
      confirmLabel: string;
      danger: boolean;
      resolve: (ok: boolean) => void;
    };

/**
 * Open dialogs, bottom to top. Pad settings, the fader dialog and Settings stand alone;
 * prompts and confirms stack on whatever opened them and resolve when closed.
 */
export const dialogStack = writable<DialogRequest[]>([]);
/** The topmost dialog, or null. */
export const dialog = derived(dialogStack, ($s) => $s.at(-1) ?? null);

/** A dialog closed without an answer: a prompt gives null, a confirm gives false. */
function settle(d: DialogRequest) {
  if (d.kind === 'prompt') d.resolve(null);
  else if (d.kind === 'confirm') d.resolve(false);
}

/** Close `d` (default: the topmost dialog). */
export function closeDialog(d?: DialogRequest) {
  dialogStack.update((s) => {
    const gone = d ?? s.at(-1);
    if (gone) settle(gone);
    return s.filter((x) => x !== gone);
  });
}

const showAlone = (req: DialogRequest) =>
  dialogStack.update((s) => {
    s.forEach(settle);
    return [req];
  });

/** The dialog host sets this when it mounts; until then prompts fall back to the browser's. */
export const dialogHost = { mounted: false };

export const openPadSettings = (i: number) => showAlone({ kind: 'padSettings', i });
export const openFader = (i: number) => showAlone({ kind: 'fader', i });
export const openSettings = (section: SettingsSection = 'general') =>
  showAlone({ kind: 'settings', section });

export function prompt(title: string, value = '', confirmLabel = 'Save'): Promise<string | null> {
  if (!dialogHost.mounted) return Promise.resolve(window.prompt(title, value));
  return new Promise((resolve) =>
    dialogStack.update((s) => [...s, { kind: 'prompt', title, value, confirmLabel, resolve }]),
  );
}

export function confirm(
  title: string,
  message: string,
  confirmLabel = 'Delete',
  danger = true,
): Promise<boolean> {
  if (!dialogHost.mounted) return Promise.resolve(window.confirm(`${title}\n${message}`));
  return new Promise((resolve) =>
    dialogStack.update((s) => [...s, { kind: 'confirm', title, message, confirmLabel, danger, resolve }]),
  );
}

export const AUDIO_EXTENSIONS = ['mp3', 'wav', 'ogg', 'flac'];
export const isSupportedAudio = (name: string) =>
  AUDIO_EXTENSIONS.includes(name.split('.').pop()?.toLowerCase() ?? '');

/** Native open-file dialog (Tauri dialog plugin); resolves null when cancelled. */
export const pickAudioFile = () =>
  invoke<string | null>('plugin:dialog|open', {
    options: { multiple: false, filters: [{ name: 'Audio', extensions: AUDIO_EXTENSIONS }] },
  });

/** Native folder dialog; resolves null when cancelled. */
export const pickFolder = () => invoke<string | null>('plugin:dialog|open', { options: { directory: true, multiple: false } });
