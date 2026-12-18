// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The Backend interface: everything the frontend asks of the outside world. tauri.ts
// implements it over Tauri commands and events, mock.ts with fixtures for a plain browser.

import type {
  AppInfo,
  BackendEvent,
  BackendEvents,
  ConnectionInfo,
  ErrorCode,
  IpcError,
  LaunchArgs,
  Method,
  ParamsOf,
  ResultOf,
  Topic,
} from './types';

export type Unsubscribe = () => void;

export interface Backend {
  /** Which implementation this is. */
  readonly kind: 'tauri' | 'mock';
  /** One daemon request. Rejects with a BackendError. */
  request<M extends Method>(method: M, params?: ParamsOf<M>): Promise<ResultOf<M>>;
  /**
   * Declares interest in daemon event topics. Reference-counted across callers: the daemon is
   * subscribed to the union of all live subscriptions. Call the returned function to release.
   */
  subscribe(topics: readonly Topic[]): Unsubscribe;
  /** Listens to an event. Call the returned function to stop. */
  on<E extends BackendEvent>(event: E, handler: (payload: BackendEvents[E]) => void): Unsubscribe;
  /** The current daemon connection. */
  connection(): Promise<ConnectionInfo>;
  /** Starts the daemon. Rejects with a message if it cannot be started. */
  startDaemon(): Promise<void>;
  appInfo(): Promise<AppInfo>;
  /** The arguments this window was started with. */
  launchArgs(): Promise<LaunchArgs>;
}

/** A failed daemon request: the daemon's code and message, or a client code. */
export class BackendError extends Error implements IpcError {
  readonly code: ErrorCode;

  constructor(code: ErrorCode, message: string) {
    super(message);
    this.name = 'BackendError';
    this.code = code;
  }

  /** Wraps whatever a rejected request produced. */
  static from(e: unknown): BackendError {
    if (e instanceof BackendError) return e;
    if (typeof e === 'object' && e !== null && 'code' in e && 'message' in e) {
      const { code, message } = e as { code: unknown; message: unknown };
      if (typeof code === 'string' && typeof message === 'string') {
        return new BackendError(code as ErrorCode, message);
      }
    }
    return new BackendError('internal', e instanceof Error ? e.message : String(e));
  }
}

/**
 * Reference-counted topic subscriptions. `apply` receives the full, sorted topic set whenever
 * it changes.
 */
export class TopicSet {
  private readonly counts = new Map<Topic, number>();
  private current = '';

  constructor(private readonly apply: (topics: Topic[]) => void) {}

  add(topics: readonly Topic[]): Unsubscribe {
    const unique = [...new Set(topics)];
    for (const t of unique) this.counts.set(t, (this.counts.get(t) ?? 0) + 1);
    this.flush();
    let released = false;
    return () => {
      if (released) return;
      released = true;
      for (const t of unique) {
        const n = (this.counts.get(t) ?? 0) - 1;
        if (n > 0) this.counts.set(t, n);
        else this.counts.delete(t);
      }
      this.flush();
    };
  }

  topics(): Topic[] {
    return [...this.counts.keys()].sort();
  }

  private flush(): void {
    const topics = this.topics();
    const key = topics.join(',');
    if (key === this.current) return;
    this.current = key;
    this.apply(topics);
  }
}
