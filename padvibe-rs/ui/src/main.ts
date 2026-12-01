import { mount } from 'svelte';
import './lib/fonts.css';
import './lib/theme.css';
import App from './App.svelte';
import { initStores } from './lib/stores';
import TimerWindow from './timer/TimerWindow.svelte';

async function boot() {
  // In a plain browser (npm run dev) there is no Rust core, so a fake engine answers instead.
  if (!('__TAURI_INTERNALS__' in window)) (await import('./dev/demoBackend')).startDemo();
  // The always-on-top timer is a second webview (`index.html?window=timer`) with the same stores.
  const timer = new URLSearchParams(location.search).get('window') === 'timer';
  mount(timer ? TimerWindow : App, { target: document.getElementById('app')! });
  await initStores();
}
boot();
