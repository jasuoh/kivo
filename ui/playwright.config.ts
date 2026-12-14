import { existsSync } from 'node:fs';
import { defineConfig } from '@playwright/test';

// Each worktree has its own PORT in the repo-root .env (AGENTS.md section 5).
const rootEnv = new URL('../.env', import.meta.url);
if (existsSync(rootEnv)) process.loadEnvFile(rootEnv);

const port = Number(process.env.PORT ?? 5173);

export default defineConfig({
  testDir: './tests',
  outputDir: '../.playwright-cli/test-results',
  use: { baseURL: `http://127.0.0.1:${port}` },
  webServer: {
    command: `npx vite --port ${port} --strictPort --host 127.0.0.1`,
    url: `http://127.0.0.1:${port}`,
    reuseExistingServer: false,
  },
});
