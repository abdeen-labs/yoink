// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Changing a few settings from outside the Settings view (the export panel's preferences):
// `settings.get`, change, `settings.set` with the whole object, through the daemon. Changes are
// applied one after another, so two quick changes do not overwrite each other. Without a daemon
// nothing is stored (the caller keeps its values for the session). Failures are logged, never
// thrown. The Settings view will own a shared settings store; this helper should then go
// through it.

import { backend, BackendError, type Settings } from '../api';

let queue: Promise<unknown> = Promise.resolve();

/**
 * Applies `change` to the daemon's current settings and stores them. Resolves true when they
 * were stored, false without a daemon or on failure.
 */
export function updateSettings(what: string, change: (s: Settings) => void): Promise<boolean> {
  const run = async (): Promise<boolean> => {
    try {
      const current = await backend.request('settings.get');
      const next = structuredClone(current);
      change(next);
      await backend.request('settings.set', { settings: next });
      return true;
    } catch (e) {
      const err = BackendError.from(e);
      if (err.code === 'not_connected' || err.code === 'disconnected') {
        console.info(`settings: ${what} kept for this session (no recorder)`);
      } else {
        console.warn(`settings: ${what} not stored`, err);
        backend.uiLog('warn', `settings: ${what} not stored: ${err.code}: ${err.message}`);
      }
      return false;
    }
  };
  const result = queue.then(run, run);
  queue = result;
  return result;
}
