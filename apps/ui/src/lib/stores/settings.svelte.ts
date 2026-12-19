// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The one settings store of the window (architecture 14.3): the recorder's copy, the edited
// copy and the send queue of ui-spec 8.1 (settings-apply.ts), as runes state. The Settings
// view and the export panel's preferences (settings-io.ts) both go through it, so their
// requests never race. Settings are read when the view opens and whenever the connection comes
// (back) up; the window never writes settings.json itself.

import { backend, BackendError } from '../api';
import type { Settings } from '../api/types';
import { SettingsQueue, type FieldStatus } from '../settings-apply';
import { defaultSettings } from '../settings-defaults';

class SettingsStore {
  /** What the page shows (null until read from the recorder). */
  edited: Settings | null = $state.raw(null);
  /** The recorder's settings as it last reported them. */
  recorder: Settings | null = $state.raw(null);
  /** The last settings read, kept while the recorder is away so the page still shows them. */
  private lastKnown: Settings | null = $state.raw(null);
  /** What the rows show: the edited copy, else the last known settings, else the defaults. */
  view: Settings = $derived(this.edited ?? this.lastKnown ?? defaultSettings());
  /** Changes with every status change, so readers of `statusFor` update. */
  private statusVersion = $state(0);
  connected = $state(false);
  /** The recorder is connected and the settings have been read. */
  ready = $derived(this.edited !== null && this.connected);
  /** A load failed (shown instead of the rows). */
  loadError: string | null = $state(null);

  private readonly queue = new SettingsQueue({
    send: (settings) => backend.request('settings.set', { settings }),
    clock: {
      set: (fn, ms) => setTimeout(fn, ms),
      clear: (h) => clearTimeout(h as ReturnType<typeof setTimeout>),
    },
    changed: () => this.sync(),
  });

  private started = false;
  private viewOpen = false;
  private loading: Promise<boolean> | null = null;
  private generation = 0;

  private sync(): void {
    this.edited = this.queue.edited ? structuredClone(this.queue.edited) : null;
    if (this.edited) this.lastKnown = this.edited;
    this.recorder = this.queue.recorder;
    this.statusVersion++;
  }

  private start(): void {
    if (this.started) return;
    this.started = true;
    backend.on('connection', (c) => {
      const was = this.connected;
      this.connected = c.connected;
      if (!c.connected) {
        this.generation++;
        this.loading = null;
        this.queue.reset();
      } else if (!was && (this.viewOpen || this.queue.recorder !== null)) {
        void this.load();
      }
    });
    backend.connection().then(
      (c) => {
        this.connected = c.connected;
        if (c.connected && this.viewOpen && !this.queue.recorder) void this.load();
      },
      () => {},
    );
  }

  /** Reads the recorder's settings. Resolves true when they were read. */
  load(): Promise<boolean> {
    if (this.loading) return this.loading;
    const gen = ++this.generation;
    const run = async (): Promise<boolean> => {
      try {
        const s = await backend.request('settings.get');
        if (gen !== this.generation) return false;
        this.connected = true;
        this.loadError = null;
        this.queue.load(s);
        return true;
      } catch (e) {
        const err = BackendError.from(e);
        if (gen === this.generation && err.code !== 'not_connected' && err.code !== 'disconnected') {
          this.loadError = err.message;
        }
        return false;
      } finally {
        if (gen === this.generation) this.loading = null;
      }
    };
    this.loading = run();
    return this.loading;
  }

  /** The Settings view opened: read the settings afresh. */
  open(): void {
    this.start();
    this.viewOpen = true;
    void this.load();
  }

  /** The Settings view closed: pending edits are sent now and no timer is left running. */
  close(): void {
    this.viewOpen = false;
    this.queue.dispose();
  }

  /**
   * Changes the edited copy; it is sent 150 or 600 ms after the last change. A control of more
   * than one path gives them all as `row`, so the edit clears its status on each.
   */
  change(fn: (s: Settings) => void, row?: readonly string[]): string[] {
    return this.queue.change(fn, row);
  }

  /** Sends pending changes at once; true when the recorder took them. */
  flush(): Promise<boolean> {
    return this.queue.flush();
  }

  /** The inline status ("Recording restarted", "Not applied: …") of the first of `paths` with one. */
  statusFor(paths: readonly string[]): FieldStatus | null {
    void this.statusVersion;
    return this.queue.statusFor(paths);
  }

  /** A control of `path` has focus: answers do not overwrite what it shows. */
  beginEdit(path: string): void {
    this.queue.beginEdit(path);
  }

  endEdit(path: string): void {
    this.queue.endEdit(path);
  }

  /**
   * Changes settings from outside the view (the export panel): reads them first if needed,
   * applies `change` and sends at once. False without a recorder or on a refusal.
   */
  async update(change: (s: Settings) => void): Promise<boolean> {
    this.start();
    if (!this.queue.edited && !(await this.load())) return false;
    this.queue.change(change);
    return this.queue.flush();
  }
}

export const settingsStore = new SettingsStore();
