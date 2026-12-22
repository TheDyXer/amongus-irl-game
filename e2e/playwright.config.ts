import { defineConfig } from '@playwright/test';
import { OUT } from './server';

export default defineConfig({
  testDir: '.',
  outputDir: `${OUT}/e2e-results`,
  globalSetup: './server.ts',
  globalTimeout: 10 * 60_000,
  timeout: 3 * 60_000,
  expect: { timeout: 15_000 },
  workers: 1, // one server has one game
  forbidOnly: true,
  reporter: 'list',
  use: {
    actionTimeout: 15_000,
    navigationTimeout: 15_000,
    launchOptions: { args: ['--mute-audio'] },
    trace: 'retain-on-failure',
  },
});
