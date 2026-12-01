import { mount } from 'svelte';
import './lib/fonts.css';
import './lib/theme.css';
import App from './App.svelte';
import { initStores } from './lib/stores';

async function boot() {
  // In a plain browser (npm run dev) there is no Rust core, so a fake engine answers instead.
  if (!('__TAURI_INTERNALS__' in window)) (await import('./dev/demoBackend')).startDemo();
  mount(App, { target: document.getElementById('app')! });
  await initStores();
}
boot();
