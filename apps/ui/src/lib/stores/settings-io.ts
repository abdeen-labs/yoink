// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Changing a few settings from outside the Settings view (the export panel's preferences).
// Goes through the shared settings store, so these changes and the Settings view's share one
// queue and never overwrite each other. Without a daemon nothing is stored (the caller keeps
// its values for the session). Failures are logged, never thrown.

import { backend, type Settings } from '../api';
import { settingsStore } from './settings.svelte';

/**
 * Applies `change` to the recorder's current settings and stores them. Resolves true when they
 * were stored, false without a daemon or on failure.
 */
export async function updateSettings(what: string, change: (s: Settings) => void): Promise<boolean> {
  try {
    const stored = await settingsStore.update(change);
    if (!stored) {
      if (settingsStore.connected) backend.uiLog('warn', `settings: ${what} not stored`);
      else console.info(`settings: ${what} kept for this session (no recorder)`);
    }
    return stored;
  } catch (e) {
    console.warn(`settings: ${what} not stored`, e);
    return false;
  }
}
