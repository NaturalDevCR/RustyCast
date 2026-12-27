import { defineConfig } from '@playwright/test'

/** Runs the real server with an empty data folder. Build web and server first. */
export default defineConfig({
  testDir: 'e2e',
  timeout: 60_000,
  workers: 1,
  reporter: process.env.CI ? 'github' : 'list',
  use: {
    baseURL: 'http://127.0.0.1:8765',
    // The installed browser, so nothing has to be downloaded.
    channel: 'chrome',
    locale: 'en-US',
    trace: 'retain-on-failure',
    launchOptions: { args: ['--autoplay-policy=no-user-gesture-required'] },
  },
  webServer: {
    command: 'node e2e/server.ts',
    url: 'http://127.0.0.1:8765/healthz',
    // The fake releases may have to be compiled first.
    timeout: 180_000,
    stdout: 'pipe',
  },
})
