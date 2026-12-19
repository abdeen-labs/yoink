// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The update half of the mock backend (D-57, ui-spec 4.3). Part of the mock chunk. An installed
// copy on 0.1.0 is offered 0.2.0, whose notes are what waits under Unreleased in the bundled
// changelog, or the newest version's section when nothing waits there.
// A check takes about a second; an install walks through downloading (with progress) and
// installing, then, as the preview cannot exit, comes back idle as if it were on 0.2.0.
//
// `&update=` picks the situation (any view):
//   available  the default: an installed copy, 0.2.0 available
//   portable   a portable copy, 0.2.0 available (it only opens the download page)
//   off        a development build: never checks
//   uptodate   an installed copy, up to date, last checked today
//   never      an installed copy that has never checked
//   error      0.2.0 available, the last check failed, and an install fails while downloading
//   busy       0.2.0 available, and Update now is refused because an export is running

import { BackendError } from './backend';
import type { UpdateAvailable, UpdateStatus } from './types';
import { BUNDLED_CHANGELOG } from '../changelog-bundled';
import { notesFor, parseChangelog } from '../changelog';

export const updateScenarios = ['available', 'portable', 'off', 'uptodate', 'never', 'error', 'busy'] as const;
export type UpdateScenario = (typeof updateScenarios)[number];

const LATENCY_MS = 30;
const CHECK_MS = 1000;
const STEP_MS = 150;
const INSTALL_MS = 1500;
const TOTAL_BYTES = 34_000_000;
const STEP_BYTES = 2_300_000;

const delay = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

export function pickUpdateScenario(search: string): UpdateScenario {
  const v = new URLSearchParams(search).get('update');
  return (updateScenarios as readonly string[]).includes(v ?? '') ? (v as UpdateScenario) : 'available';
}

/** The notes the mock update shows: what waits under Unreleased, or else the newest version's. */
function fixtureNotes(): string {
  const waiting = notesFor(BUNDLED_CHANGELOG, 'Unreleased');
  if (waiting !== '') return waiting;
  const newest = parseChangelog(BUNDLED_CHANGELOG)[0];
  return newest ? notesFor(BUNDLED_CHANGELOG, newest.version) : '';
}

function availableFixture(): UpdateAvailable {
  return { version: '0.2.0', notes: fixtureNotes(), published: '2027-01-10T12:00:00Z' };
}

/** The status a scenario starts with. */
export function updateFixture(scenario: UpdateScenario): UpdateStatus {
  const checked = new Date(Date.now() - 2 * 3600_000).toISOString();
  const base: UpdateStatus = {
    channel: 'installed',
    current: '0.1.0',
    phase: 'idle',
    available: availableFixture(),
    checked_at: checked,
    error: null,
    progress: null,
  };
  switch (scenario) {
    case 'available':
    case 'busy':
      return base;
    case 'portable':
      return { ...base, channel: 'portable' };
    case 'off':
      return { ...base, channel: 'off', available: null, checked_at: null };
    case 'uptodate':
      return { ...base, available: null };
    case 'never':
      return { ...base, available: null, checked_at: null };
    case 'error':
      return { ...base, error: 'The last check failed: GitHub could not be reached.' };
  }
}

export interface MockUpdate {
  status(): Promise<UpdateStatus>;
  check(): Promise<UpdateStatus>;
  install(): Promise<void>;
  openDownloadPage(): Promise<void>;
}

export function createMockUpdate(scenario: UpdateScenario, emit: (status: UpdateStatus) => void): MockUpdate {
  let status = updateFixture(scenario);

  function set(next: UpdateStatus): void {
    status = next;
    emit({ ...status });
  }

  function refuseWhenBusy(): void {
    if (status.phase !== 'idle') {
      throw new BackendError('busy', status.phase === 'checking' ? 'A check is already running.' : 'An update is already being installed.');
    }
  }

  async function download(): Promise<void> {
    let received = 0;
    while (received < TOTAL_BYTES) {
      await delay(STEP_MS);
      received = Math.min(TOTAL_BYTES, received + STEP_BYTES);
      if (scenario === 'error' && received > TOTAL_BYTES / 2) {
        set({ ...status, phase: 'idle', progress: null, error: 'The download stopped halfway. Check the connection and try again.' });
        return;
      }
      set({ ...status, progress: { received, total: TOTAL_BYTES } });
    }
    set({ ...status, phase: 'installing', progress: null });
    await delay(INSTALL_MS);
    // The app would exit here and the installer open it again on 0.2.0.
    console.info('mock: the installer would now replace Yoink and open it again');
    set({
      ...status,
      current: status.available?.version ?? status.current,
      phase: 'idle',
      available: null,
      checked_at: new Date().toISOString(),
    });
  }

  return {
    async status() {
      await delay(LATENCY_MS);
      return { ...status };
    },

    async check() {
      await delay(LATENCY_MS);
      if (status.channel === 'off') throw new BackendError('update_off', 'This copy does not check for updates.');
      refuseWhenBusy();
      set({ ...status, phase: 'checking', error: null });
      await delay(CHECK_MS);
      if (scenario === 'error') {
        set({ ...status, phase: 'idle', error: 'The check failed: GitHub could not be reached.' });
      } else {
        const found = scenario === 'uptodate' || scenario === 'never' || status.current !== '0.1.0' ? null : availableFixture();
        set({ ...status, phase: 'idle', available: found, checked_at: new Date().toISOString() });
      }
      return { ...status };
    },

    async install() {
      await delay(LATENCY_MS);
      if (status.channel === 'off') throw new BackendError('update_off', 'This copy does not check for updates.');
      if (status.channel === 'portable') {
        throw new BackendError('update_portable', 'A portable copy cannot update itself. Download the new zip instead.');
      }
      if (!status.available) throw new BackendError('update_none', 'There is no update to install.');
      if (scenario === 'busy') {
        throw new BackendError('busy', 'An export is running. Update when it has finished.');
      }
      refuseWhenBusy();
      set({ ...status, phase: 'downloading', error: null, progress: { received: 0, total: TOTAL_BYTES } });
      void download();
    },

    async openDownloadPage() {
      await delay(LATENCY_MS);
      console.info('mock: update_open_download_page');
    },
  };
}
