import { existsSync } from 'node:fs';
import { defineConfig } from 'vitest/config';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// Each worktree has its own PORT in ui/.env (AGENTS.md section 5).
if (existsSync('.env')) process.loadEnvFile('.env');

export default defineConfig({
  plugins: [svelte()],
  // The app serves the built bundle from a custom scheme, so asset paths must be relative.
  base: './',
  server: { port: Number(process.env.PORT ?? 5173), strictPort: true },
  test: { include: ['src/**/*.test.ts'], environment: 'node' },
});
