// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

/// <reference types="svelte" />
/// <reference types="vite/client" />

// For `tsc`, which does not read .svelte files (svelte-check checks them with real types).
declare module '*.svelte' {
  import type { Component } from 'svelte';
  const component: Component<Record<string, never>>;
  export default component;
}

/** CHANGELOG.md at build time (vite.config.ts); "" when it could not be read. */
declare const __YOINK_CHANGELOG__: string;
