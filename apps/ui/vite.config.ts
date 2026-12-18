// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { devMedia } from './scripts/dev-media-plugin.mjs';
import { requireFont } from './scripts/require-font-plugin.mjs';

// Tauri expects a fixed port and its own console output. Loopback only: never listen on a
// network address (no firewall prompt, nothing exposed).
export default defineConfig({
  // devMedia serves .dev-media/ at /dev-media/ for the mock editor; dev server only.
  // requireFont stops the dev server and the build when the Allo typeface is missing.
  plugins: [svelte(), devMedia(new URL('.dev-media/', import.meta.url)), requireFont()],
  clearScreen: false,
  server: {
    host: '127.0.0.1',
    port: 1420,
    strictPort: true,
    hmr: { host: '127.0.0.1' },
  },
  build: {
    // WebView2 is evergreen Chromium.
    target: 'es2022',
    cssTarget: 'chrome120',
  },
});
