// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// How the settings page applies changes (ui-spec 8.1), as plain code without Svelte or the
// backend so `node src/lib/settings-apply.test.ts` can check it: field paths, which changes
// restart the buffer, the two delays, one request at a time with the latest edit winning, the
// answer not overwriting a control that is being edited, and going back on a refusal.
//
// A field path names one leaf of the settings object, such as `video.fps` or `games.always`
// (lists are leaves). The queue sends the whole object; the paths only decide the delay and
// where an inline status shows.

import type { Settings, SettingsSetResult } from './api/types';

/** Delay after the last edit, ms (ui-spec 8.1). */
export const APPLY_DELAY_MS = 150;
/** Delay after the last edit when the change restarts the buffer, ms. */
export const RESTART_DELAY_MS = 600;

/** Settings whose change restarts the recorder's buffer (architecture 11.2, the restart set). */
export const RESTART_PATHS = ['replay.seconds', 'video', 'capture.display', 'audio.bitrate_kbps'] as const;

type Obj = Record<string, unknown>;

function isObj(v: unknown): v is Obj {
  return typeof v === 'object' && v !== null && !Array.isArray(v);
}

/** The value at `path`, or undefined. */
export function getPath(root: unknown, path: string): unknown {
  let cur: unknown = root;
  for (const key of path.split('.')) {
    if (!isObj(cur)) return undefined;
    cur = cur[key];
  }
  return cur;
}

/** Sets the value at `path` (the parents must exist). Values are copied, never shared. */
export function setPath(root: unknown, path: string, value: unknown): void {
  const keys = path.split('.');
  const last = keys.pop();
  let cur: unknown = root;
  for (const key of keys) {
    if (!isObj(cur)) return;
    cur = cur[key];
  }
  if (isObj(cur) && last !== undefined) cur[last] = structuredClone(value);
}

function same(a: unknown, b: unknown): boolean {
  return a === b || JSON.stringify(a) === JSON.stringify(b);
}

/** Leaf paths whose values differ between `a` and `b`. */
export function changedPaths(a: unknown, b: unknown, prefix = ''): string[] {
  if (isObj(a) && isObj(b)) {
    const keys = new Set([...Object.keys(a), ...Object.keys(b)]);
    const out: string[] = [];
    for (const k of keys) out.push(...changedPaths(a[k], b[k], prefix ? `${prefix}.${k}` : k));
    return out;
  }
  return same(a, b) || prefix === '' ? [] : [prefix];
}

/** True when changing `path` restarts the buffer. */
export function restartsBuffer(path: string): boolean {
  return RESTART_PATHS.some((p) => path === p || path.startsWith(`${p}.`));
}

/** The delay before sending changes to `paths`. */
export function delayFor(paths: Iterable<string>): number {
  for (const p of paths) if (restartsBuffer(p)) return RESTART_DELAY_MS;
  return APPLY_DELAY_MS;
}

/**
 * The page's copy after an answer: the recorder's settings, except at `keep` (controls being
 * edited and edits made after the request left), which keep the page's values.
 */
export function mergeAnswer(answer: Settings, edited: Settings, keep: Iterable<string>): Settings {
  const out = structuredClone(answer);
  for (const p of keep) setPath(out, p, getPath(edited, p));
  return out;
}

/** An inline status beside the control of a path. */
export interface FieldStatus {
  text: string;
  tone: 'ok' | 'warn' | 'err';
  transient: boolean;
}

/** Timers, injected so the tests can run them by hand. */
export interface Clock {
  set(fn: () => void, ms: number): unknown;
  clear(handle: unknown): void;
}

export interface QueueDeps {
  /** `settings.set`; rejects with `{ code, message }` when the recorder refuses. */
  send(settings: Settings): Promise<SettingsSetResult>;
  clock: Clock;
  /** Called after every change of `recorder`, `edited` or the statuses. */
  changed(): void;
}

const BUFFER_RESTARTED = 'Recording restarted';

function reason(e: unknown): string {
  if (typeof e === 'object' && e !== null && 'message' in e) {
    const m = String((e as { message: unknown }).message).trim();
    if (m) return m.replace(/\.$/, '');
  }
  return 'the recorder did not answer';
}

/**
 * The page's settings: the recorder's copy, the edited copy and the send queue. One request at
 * a time; edits made while it is on its way are sent after it, so the latest wins.
 */
export class SettingsQueue {
  /** The recorder's settings as it last reported them. */
  recorder: Settings | null = null;
  /** What the page shows. */
  edited: Settings | null = null;
  /** Inline statuses by path. */
  statuses = new Map<string, FieldStatus>();

  /** Paths whose control has focus and is being edited. */
  private readonly editing = new Set<string>();
  /** Edited, not yet sent. */
  private readonly dirty = new Set<string>();
  private timer: unknown = null;
  private inflight = false;
  /** The timer ran out while a request was on its way. */
  private sendWhenIdle = false;
  /** Waiting for the next answer that includes the current edits (`flush`). */
  private waiters: ((ok: boolean) => void)[] = [];

  private readonly deps: QueueDeps;

  constructor(deps: QueueDeps) {
    this.deps = deps;
  }

  /** Settings read from the recorder (`settings.get`). Pending edits are kept and still sent. */
  load(settings: Settings): void {
    this.recorder = structuredClone(settings);
    const edited = this.edited;
    this.edited = edited ? mergeAnswer(settings, edited, [...this.dirty, ...this.editing]) : structuredClone(settings);
    this.deps.changed();
  }

  /** Forgets everything (the recorder went away); pending flushes resolve false. */
  reset(): void {
    this.cancelTimer();
    this.recorder = null;
    this.edited = null;
    this.dirty.clear();
    this.statuses.clear();
    this.sendWhenIdle = false;
    this.resolveWaiters(false);
    this.deps.changed();
  }

  /** True while edits wait to be sent or a request is on its way. */
  get busy(): boolean {
    return this.inflight || this.dirty.size > 0;
  }

  /**
   * Applies a change to the edited copy; returns the paths it changed. `row` names all paths of
   * the control that made the change, when it has more than one: editing a control clears its
   * status, also on a path the edit left as it was.
   */
  change(fn: (s: Settings) => void, row: readonly string[] = []): string[] {
    const edited = this.edited;
    if (!edited) return [];
    const before = structuredClone(edited);
    fn(edited);
    const paths = changedPaths(before, edited);
    if (paths.length === 0) return paths;
    for (const p of paths) {
      this.dirty.add(p);
      this.statuses.delete(p);
    }
    for (const k of this.statuses.keys()) {
      if (row.some((p) => k === p || k.startsWith(`${p}.`))) this.statuses.delete(k);
    }
    this.schedule(delayFor(this.dirty));
    this.deps.changed();
    return paths;
  }

  /** Sends pending edits now (no delay). Resolves true when the recorder took them. */
  flush(): Promise<boolean> {
    if (!this.busy) return Promise.resolve(this.recorder !== null);
    const done = new Promise<boolean>((resolve) => this.waiters.push(resolve));
    this.cancelTimer();
    this.fire();
    return done;
  }

  /** A control of `path` got focus: answers do not overwrite it until `endEdit`. */
  beginEdit(path: string): void {
    this.editing.add(path);
  }

  endEdit(path: string): void {
    this.editing.delete(path);
  }

  /** The status of the first of `paths` that has one. */
  statusFor(paths: readonly string[]): FieldStatus | null {
    for (const p of paths) {
      for (const [k, s] of this.statuses) if (k === p || k.startsWith(`${p}.`)) return s;
    }
    return null;
  }

  /** Stops the timer (the view closed). Edits still pending are sent now. */
  dispose(): void {
    if (this.timer !== null) {
      this.cancelTimer();
      this.fire();
    }
  }

  private schedule(ms: number): void {
    this.cancelTimer();
    this.timer = this.deps.clock.set(() => {
      this.timer = null;
      this.fire();
    }, ms);
  }

  private cancelTimer(): void {
    if (this.timer !== null) this.deps.clock.clear(this.timer);
    this.timer = null;
  }

  private fire(): void {
    if (this.inflight) {
      this.sendWhenIdle = true;
      return;
    }
    if (!this.edited || this.dirty.size === 0) {
      this.resolveWaiters(this.recorder !== null);
      return;
    }
    const sent = [...this.dirty];
    this.dirty.clear();
    this.inflight = true;
    const waiters = this.waiters;
    this.waiters = [];
    const snapshot = structuredClone(this.edited);
    this.deps.send(snapshot).then(
      (r) => this.answered(sent, r, waiters),
      (e: unknown) => this.refused(sent, e, waiters),
    );
  }

  private answered(sent: string[], r: SettingsSetResult, waiters: ((ok: boolean) => void)[]): void {
    this.inflight = false;
    this.recorder = structuredClone(r.settings);
    if (this.edited) this.edited = mergeAnswer(r.settings, this.edited, [...this.dirty, ...this.editing]);
    if (r.restarted) {
      const restarting = sent.filter(restartsBuffer);
      for (const p of restarting.length > 0 ? restarting : sent) {
        this.statuses.set(p, { text: BUFFER_RESTARTED, tone: 'ok', transient: true });
      }
    }
    for (const w of waiters) w(true);
    this.next();
  }

  private refused(sent: string[], e: unknown, waiters: ((ok: boolean) => void)[]): void {
    this.inflight = false;
    const text = `Not applied: ${reason(e)}`;
    for (const p of sent) {
      // An edit made since then stays; the rest goes back to the recorder's value.
      if (!this.dirty.has(p) && this.edited && this.recorder) setPath(this.edited, p, getPath(this.recorder, p));
      this.statuses.set(p, { text, tone: 'err', transient: false });
    }
    for (const w of waiters) w(false);
    this.next();
  }

  private next(): void {
    const again = this.sendWhenIdle || (this.waiters.length > 0 && this.timer === null);
    this.sendWhenIdle = false;
    this.deps.changed();
    if (again) this.fire();
  }

  private resolveWaiters(ok: boolean): void {
    const w = this.waiters;
    this.waiters = [];
    for (const f of w) f(ok);
  }
}
