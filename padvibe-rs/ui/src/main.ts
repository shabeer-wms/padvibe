import { mount } from 'svelte';
import './lib/fonts.css';
import './lib/theme.css';
import App from './App.svelte';
import { initStores } from './lib/stores';
import TimerWindow from './timer/TimerWindow.svelte';

// No native webview menu (Inspect Element, Reload): the app has its own right-click menus.
// Text fields keep the native Cut/Copy/Paste menu.
document.addEventListener('contextmenu', (e) => {
  if (!(e.target as HTMLElement | null)?.closest('input, textarea, [contenteditable="true"]')) e.preventDefault();
});

async function boot() {
  // In a plain browser under `npm run dev` there is no Rust core, so a fake engine answers instead.
  // Dev only: the production build drops the demo backend and its test hook.
  if (import.meta.env.DEV && !('__TAURI_INTERNALS__' in window)) (await import('./dev/demoBackend')).startDemo();
  // The always-on-top timer is a second webview (`index.html?window=timer`) with the same stores.
  const timer = new URLSearchParams(location.search).get('window') === 'timer';
  mount(timer ? TimerWindow : App, { target: document.getElementById('app')! });
  await initStores();
}
boot();
