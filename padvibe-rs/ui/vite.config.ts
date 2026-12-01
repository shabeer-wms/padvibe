import { configDefaults, defineConfig } from 'vitest/config';
import { svelte } from '@sveltejs/vite-plugin-svelte';

export default defineConfig(({ mode }) => ({
  plugins: [svelte()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  // Svelte resolves its browser build only with this condition, which component tests need.
  resolve: mode === 'test' ? { conditions: ['browser'] } : undefined,
  test: {
    environment: 'jsdom',
    setupFiles: ['src/test/setup.ts'],
    // Playwright specs run under `npm run e2e`, not vitest.
    exclude: [...configDefaults.exclude, 'e2e/**'],
  },
}));
