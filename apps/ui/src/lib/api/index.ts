// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Picks the Backend: Tauri commands inside the app, fixtures in a plain browser. Both are
// loaded with a dynamic import, so the mock is a separate chunk that the app never loads.

import type { Backend } from './backend';

export { BackendError, type Backend, type Unsubscribe } from './backend';
export type * from './types';

/** True when the page runs inside the Tauri window. */
export const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

export const backend: Backend = inTauri
  ? (await import('./tauri')).createTauriBackend()
  : (await import('./mock')).createMockBackend(window.location.search);
