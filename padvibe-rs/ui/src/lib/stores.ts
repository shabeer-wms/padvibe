import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { derived, writable } from 'svelte/store';
import { getState } from './api';
import { applyTheme } from './theme';
import type {
  EngineView,
  FileDrop,
  LevelsSnapshot,
  MidiLearned,
  StateSnapshot,
  TransportSnapshot,
} from './types';

export const state = writable<StateSnapshot | null>(null);
export const transport = writable<TransportSnapshot | null>(null);
export const levels = writable<LevelsSnapshot | null>(null);
export const engineStatus = derived(state, ($s): EngineView | null => $s?.engine ?? null);

export interface Notice {
  id: number;
  text: string;
}
export const notices = writable<Notice[]>([]);
let nextNoticeId = 1;
export const pushNotice = (text: string) =>
  notices.update((n) => [...n, { id: nextNoticeId++, text }]);
export const dismissNotice = (id: number) => notices.update((n) => n.filter((x) => x.id !== id));

/** One-shot events: handlers are called per event, never with a stale value. */
export const onMidiLearned = (cb: (e: MidiLearned) => void): Promise<UnlistenFn> =>
  listen<MidiLearned>('midi_learned', (e) => cb(e.payload));
export const onFileDrop = (cb: (e: FileDrop) => void): Promise<UnlistenFn> =>
  listen<FileDrop>('file_drop', (e) => cb(e.payload));

/**
 * Subscribe the stores to backend events and fetch the initial state.
 * Call once at startup; the returned function detaches everything.
 */
export async function initStores(): Promise<() => void> {
  const unlisten = await Promise.all([
    listen<StateSnapshot>('state', (e) => state.set(e.payload)),
    listen<TransportSnapshot>('transport', (e) => transport.set(e.payload)),
    listen<LevelsSnapshot>('levels', (e) => levels.set(e.payload)),
    listen<string>('notice', (e) => pushNotice(e.payload)),
  ]);
  const stopTheme = state.subscribe(($s) => $s && applyTheme($s.settings.themeMode));
  try {
    state.set(await getState());
  } catch (err) {
    pushNotice(`Could not load state: ${err}`);
  }
  return () => {
    stopTheme();
    unlisten.forEach((u) => u());
  };
}
