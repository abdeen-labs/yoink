// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Daemon connection and recorder status as runes state. The window subscribes to the `status`
// topic for its whole life and fetches `status.get` once per connection; everything else
// arrives as events.

import { backend } from '../api';
import type { ConnectionInfo, RecorderStatus } from '../api/types';

/** The seven states of the recorder status control (ui-spec 4.1). */
export type RecorderView = 'buffering' | 'game' | 'paused' | 'waiting' | 'starting' | 'error' | 'nodaemon';

/** Display state of a connection and status. */
export function recorderView(connection: ConnectionInfo, status: RecorderStatus | null): RecorderView {
  if (!connection.connected) return 'nodaemon';
  if (!status) return 'starting';
  switch (status.state) {
    case 'buffering':
      return status.game ? 'game' : 'buffering';
    case 'paused':
      return 'paused';
    case 'waiting':
      return 'waiting';
    case 'error':
      return 'error';
    case 'starting':
      return 'starting';
  }
}

class Recorder {
  connection: ConnectionInfo = $state({ connected: false });
  status: RecorderStatus | null = $state(null);
  /** True once the first connection state has been read. */
  known = $state(false);
  view: RecorderView = $derived(recorderView(this.connection, this.status));

  private started = false;
  private generation = 0;

  /** Starts listening. Call once, for the life of the window. */
  start(): void {
    if (this.started) return;
    this.started = true;
    backend.on('connection', (c) => this.setConnection(c));
    backend.on('status', (s) => {
      if (this.connection.connected) this.status = s;
    });
    backend.subscribe(['status']);
    backend.connection().then(
      (c) => this.setConnection(c),
      () => this.setConnection({ connected: false }),
    );
  }

  /** Applies a status returned by a request (such as `buffer.set_paused`). */
  setStatus(s: RecorderStatus): void {
    if (this.connection.connected) this.status = s;
  }

  private setConnection(c: ConnectionInfo): void {
    const wasConnected = this.connection.connected;
    this.connection = c;
    this.known = true;
    if (!c.connected) {
      this.status = null;
      return;
    }
    if (wasConnected && this.status) return;
    const gen = ++this.generation;
    backend.request('status.get').then(
      (s) => {
        if (gen === this.generation && this.connection.connected) this.status = s;
      },
      (e: unknown) => console.warn('status.get failed', e),
    );
  }
}

export const recorder = new Recorder();
