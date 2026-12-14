import { defineConfig } from 'vitest/config';
import { svelte } from '@sveltejs/vite-plugin-svelte';

export default defineConfig({
  plugins: [svelte()],
  // The app serves the built bundle from a custom scheme, so asset paths must be relative.
  base: './',
  server: { port: Number(process.env.PORT ?? 5173), strictPort: true },
  test: { include: ['src/**/*.test.ts'], environment: 'node' },
});
