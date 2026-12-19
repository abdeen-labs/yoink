// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Updates as runes state (D-57, ui-spec 4.3): the Rust side's update status, read once and then
// followed through `update.status` events, the actions the page can ask for, and the one-time
// "Yoink was updated" notice, decided from the version this page saw last (`localStorage`).

import { backend, BackendError } from '../api';
import type { UpdateStatus } from '../api/types';
import { seenDecision } from '../update-format';
import { nav } from './nav.svelte';

/** The last version this page has seen (per profile: each profile has its own WebView2 data). */
export const LAST_SEEN_KEY = 'yoink.lastSeenVersion';

class Updates {
  /** The status from the Rust side; null until it has answered. */
  status: UpdateStatus | null = $state.raw(null);
  /** The message of an action the Rust side refused (an export is running); the next one clears it. */
  refused: string | null = $state(null);
  /** The version Yoink was just updated to, while its one-time notice shows. */
  updatedTo: string | null = $state(null);
  /** Set by the notice's What's new: Settings, About opens the block when it next shows. */
  whatsNewRequested = $state(false);
  /** The top bar's Update pill shows. */
  offered: boolean = $derived(this.status !== null && this.status.channel !== 'off' && this.status.available !== null);
  /** A check, download or install is running. */
  busy: boolean = $derived(this.status !== null && this.status.phase !== 'idle');

  private started = false;

  /** Starts listening. Call once, for the life of the window. */
  start(): void {
    if (this.started) return;
    this.started = true;
    let eventSeen = false;
    backend.on('update.status', (s) => {
      eventSeen = true;
      this.status = s;
    });
    backend.updateStatus().then(
      (s) => {
        if (!eventSeen) this.status = s;
      },
      (e: unknown) => console.warn('update_status failed', e),
    );
    backend.appInfo().then(
      (a) => this.noteVersion(a.version),
      (e: unknown) => console.warn('app_info failed', e),
    );
  }

  /** A check the user asked for. */
  async check(): Promise<void> {
    await this.run(async () => {
      this.status = await backend.updateCheck();
    });
  }

  /** Downloads and installs the available version; the rest arrives as status events. */
  async install(): Promise<void> {
    await this.run(() => backend.updateInstall());
  }

  /** The releases page in the browser (a portable copy). */
  async openDownloadPage(): Promise<void> {
    await this.run(() => backend.updateOpenDownloadPage());
  }

  /** Hides the "Yoink was updated" notice (it was already counted as seen). */
  dismissUpdated(): void {
    this.updatedTo = null;
  }

  /** The notice's What's new: Settings, About with the What's new block open. */
  openWhatsNew(): void {
    this.whatsNewRequested = true;
    nav.go('settings', 'about');
    if (nav.view === 'settings') this.updatedTo = null;
  }

  private async run(action: () => Promise<void>): Promise<void> {
    this.refused = null;
    try {
      await action();
    } catch (e) {
      this.refused = BackendError.from(e).message;
    }
  }

  /** Compares the running version with the last one seen, and remembers the running one. */
  private noteVersion(running: string): void {
    let stored: string | null;
    try {
      stored = localStorage.getItem(LAST_SEEN_KEY);
    } catch {
      return;
    }
    const decision = seenDecision(stored, running);
    if (decision.kind === 'same') return;
    if (decision.kind === 'updated') this.updatedTo = decision.to;
    try {
      localStorage.setItem(LAST_SEEN_KEY, running);
    } catch {
      // Not stored: the notice may show once more next time.
    }
  }
}

export const updates = new Updates();
