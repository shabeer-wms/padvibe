import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { derived, writable, type Readable } from 'svelte/store';
import { getState } from './api';
import { applyTheme } from './theme';
import type {
  BroadcastView,
  DecksView,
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

/** Snapshot sections that also arrive on their own, faster events (`broadcast`, `deckState`, with meters). */
export const broadcast = writable<BroadcastView | null>(null);
export const decks = writable<DecksView | null>(null);
state.subscribe(($s) => {
  if ($s?.broadcast) broadcast.set($s.broadcast);
  if ($s?.decks) decks.set($s.decks);
});

/** A meter feed for LevelMeter from any `{l, r}` level in a store. */
export const peaks = <T>(src: Readable<T>, pick: (v: T) => { l: number; r: number } | undefined) =>
  derived(src, ($v) => {
    const p = pick($v);
    return p ? { peakL: p.l, peakR: p.r } : null;
  });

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
  let gotEvent = false;
  const unlisten = await Promise.all([
    listen<StateSnapshot>('state', (e) => {
      gotEvent = true;
      state.set(e.payload);
    }),
    listen<TransportSnapshot>('transport', (e) => transport.set(e.payload)),
    listen<LevelsSnapshot>('levels', (e) => levels.set(e.payload)),
    listen<string>('notice', (e) => pushNotice(e.payload)),
    listen<BroadcastView>('broadcast', (e) => broadcast.set(e.payload)),
    listen<DecksView>('deckState', (e) => decks.set(e.payload)),
  ]);
  const stopTheme = state.subscribe(($s) => $s && applyTheme($s.settings.themeMode));
  try {
    const first = await getState();
    if (!gotEvent) state.set(first); // an event that arrived meanwhile is newer than this fetch
  } catch (err) {
    pushNotice(`Could not load state: ${err}`);
  }
  return () => {
    stopTheme();
    unlisten.forEach((u) => u());
  };
}
