import { mount } from 'svelte';
import './lib/fonts.css';
import './lib/theme.css';
import App from './App.svelte';
import { initStores } from './lib/stores';
import TimerWindow from './timer/TimerWindow.svelte';
import BroadcastWindow from './broadcast/BroadcastWindow.svelte';
import DeckWindow from './decks/DeckWindow.svelte';

// No native webview menu (Inspect Element, Reload): the app has its own right-click menus.
// Text fields keep the native Cut/Copy/Paste menu.
document.addEventListener('contextmenu', (e) => {
  if (!(e.target as HTMLElement | null)?.closest('input, textarea, [contenteditable="true"]')) e.preventDefault();
});

async function boot() {
  // In a plain browser under `npm run dev` there is no Rust core, so a fake engine answers instead.
  // Dev only: the production build drops the demo backend and its test hook.
  if (import.meta.env.DEV && !('__TAURI_INTERNALS__' in window)) (await import('./dev/demoBackend')).startDemo();
  // The timer, broadcast and deck windows are second webviews (`index.html?window=<name>`) with the same stores.
  const name = new URLSearchParams(location.search).get('window');
  const windows = { timer: TimerWindow, broadcast: BroadcastWindow, decks: DeckWindow };
  mount(windows[name as keyof typeof windows] ?? App, { target: document.getElementById('app')! });
  await initStores();
}
boot();
