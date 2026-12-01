// Entry points for the dialogs built in the next tasks (pad settings, fader,
// settings, prompts). Components only call these; the dialog host renders `dialog`.
import { invoke } from '@tauri-apps/api/core';
import { writable } from 'svelte/store';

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

export const dialog = writable<DialogRequest | null>(null);
export const closeDialog = () => dialog.set(null);

/** The dialog host sets this when it mounts; until then prompts fall back to the browser's. */
export const dialogHost = { mounted: false };

export const openPadSettings = (i: number) => dialog.set({ kind: 'padSettings', i });
export const openFader = (i: number) => dialog.set({ kind: 'fader', i });
export const openSettings = (section: SettingsSection = 'general') =>
  dialog.set({ kind: 'settings', section });

export function prompt(title: string, value = '', confirmLabel = 'Save'): Promise<string | null> {
  if (!dialogHost.mounted) return Promise.resolve(window.prompt(title, value));
  return new Promise((resolve) =>
    dialog.set({ kind: 'prompt', title, value, confirmLabel, resolve }),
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
    dialog.set({ kind: 'confirm', title, message, confirmLabel, danger, resolve }),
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
