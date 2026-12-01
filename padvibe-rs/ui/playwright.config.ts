import { defineConfig, devices } from '@playwright/test';

// WebKit stands in for the macOS WKWebView and Linux WebKitGTK; Chromium for WebView2.
// A dedicated port, and --bypass-lock (Vite 8 refuses a second dev server for one project
// otherwise), keep this apart from a `npm run dev` that is already running.
const PORT = 5183;

export default defineConfig({
  testDir: 'e2e',
  outputDir: 'test-results',
  // Each pad test takes a screenshot per name; WebKit under parallel load needs more than 30 s.
  timeout: 60_000,
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  // The timing-based canvas test needs a CPU that is not starved by many parallel browsers.
  workers: process.env.CI ? 2 : undefined,
  reporter: [['list'], ['html', { open: 'never' }]],
  use: {
    baseURL: `http://127.0.0.1:${PORT}`,
    viewport: { width: 1280, height: 720 },
    trace: 'retain-on-failure',
  },
  projects: [
    { name: 'chromium', use: { ...devices['Desktop Chrome'], viewport: { width: 1280, height: 720 } } },
    { name: 'webkit', use: { ...devices['Desktop Safari'], viewport: { width: 1280, height: 720 } } },
  ],
  webServer: {
    command: `npm run dev -- --host 127.0.0.1 --port ${PORT} --strictPort --bypass-lock`,
    url: `http://127.0.0.1:${PORT}`,
    reuseExistingServer: false,
    timeout: 60_000,
  },
});
