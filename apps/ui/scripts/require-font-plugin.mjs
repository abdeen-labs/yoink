// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries
// @ts-nocheck: Node code for Vite; the UI's TypeScript setup has no Node types.

// Build-time guard for the window's only typeface, Allo (npm package `allo-font`). Without it Vite
// only warns that the `url(...)` in tokens.css "didn't resolve at build time" and the app ships
// with no font. This plugin makes that an error: the dev server does not start and `vite build`
// fails. It runs only inside Vite and adds nothing to the built app.

import { createRequire } from 'node:module';

const FONT = 'allo-font/fonts/webfonts/AlloVariable.woff2';
const ASSET = /^assets\/AlloVariable-[\w-]+\.woff2$/;

export function requireFont() {
  return {
    name: 'yoink-require-font',
    // Dev server and build: the package must be installed.
    configResolved() {
      try {
        createRequire(import.meta.url).resolve(FONT);
      } catch {
        const error = new Error(
          `The window's typeface is missing: allo-font is not installed. Run "npm ci" in apps/ui.`,
        );
        error.stack = `Error: ${error.message}`; // one clear line, not a trace through Vite's internals
        throw error;
      }
    },
    // Build only: the bundle must carry exactly one copy of the font.
    generateBundle(_options, bundle) {
      const fonts = Object.keys(bundle).filter((name) => ASSET.test(name));
      if (fonts.length !== 1) {
        this.error(
          `The window's typeface is not in the bundle: expected one assets/AlloVariable-<hash>.woff2, ` +
            `found ${fonts.length}${fonts.length ? ` (${fonts.join(', ')})` : ''}. ` +
            `Check the @font-face url(...) in src/styles/tokens.css.`,
        );
      }
    },
  };
}
