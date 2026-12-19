// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Text of the update card and of Settings, About (ui-spec 4.3), and the "Yoink was updated"
// decision. Pure, so the unit tests can hold every line. Megabytes are decimal (D-29).

import type { UpdateProgress, UpdateStatus } from './api/types';

const MB = 1e6;

/** `12`, `34`, `0.4` (below 1 MB one decimal, so a small download does not read 0). */
export function megabytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0';
  const mb = bytes / MB;
  return mb < 1 ? mb.toFixed(1) : String(Math.round(mb));
}

/** `Downloading… 12 of 34 MB`, or `Downloading… 12 MB` when the total is not known. */
export function progressLine(progress: UpdateProgress | null): string {
  if (!progress) return 'Downloading…';
  const { received, total } = progress;
  if (total !== null && total > 0) return `Downloading… ${megabytes(received)} of ${megabytes(total)} MB`;
  return `Downloading… ${megabytes(received)} MB`;
}

/** 0..1 of the download, or null when the total is not known. */
export function progressFraction(progress: UpdateProgress | null): number | null {
  if (!progress || progress.total === null || progress.total <= 0) return null;
  return Math.min(1, Math.max(0, progress.received / progress.total));
}

const MONTHS = [
  'January',
  'February',
  'March',
  'April',
  'May',
  'June',
  'July',
  'August',
  'September',
  'October',
  'November',
  'December',
];

function pad2(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}

function dayStart(d: Date): number {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}

/**
 * When a check finished, in local time: `today at 14:02`, `yesterday at 09:15`, `on 14 December`,
 * `on 14 December 2025`; null for no time or one that cannot be read.
 */
export function checkedWhen(checkedAt: string | null, nowMs: number = Date.now()): string | null {
  if (!checkedAt) return null;
  const ms = Date.parse(checkedAt);
  if (!Number.isFinite(ms)) return null;
  const at = new Date(ms);
  const now = new Date(nowMs);
  const clock = `${pad2(at.getHours())}:${pad2(at.getMinutes())}`;
  const today = dayStart(now);
  const day = dayStart(at);
  if (day === today) return `today at ${clock}`;
  const yesterday = new Date(today);
  yesterday.setDate(yesterday.getDate() - 1);
  if (day === yesterday.getTime()) return `yesterday at ${clock}`;
  const base = `on ${at.getDate()} ${MONTHS[at.getMonth()]}`;
  return at.getFullYear() === now.getFullYear() ? base : `${base} ${at.getFullYear()}`;
}

/** The state beside the version in Settings, About, and its tone. */
export interface AboutState {
  text: string;
  tone: 'muted' | 'news' | 'err';
}

/**
 * The line under the version in Settings, About: `Checking…`, `Downloading…`, `Installing…`, the
 * error sentence, `0.2.0 is available`, `Up to date · last checked today at 14:02`; null when
 * there is nothing to say (never checked, or a copy that does not check).
 */
export function aboutState(status: UpdateStatus | null, nowMs: number = Date.now()): AboutState | null {
  if (!status || status.channel === 'off') return null;
  switch (status.phase) {
    case 'checking':
      return { text: 'Checking…', tone: 'muted' };
    case 'downloading':
      return { text: progressLine(status.progress), tone: 'muted' };
    case 'installing':
      return { text: 'Installing…', tone: 'muted' };
    case 'idle':
      break;
  }
  if (status.error) return { text: status.error, tone: 'err' };
  if (status.available) return { text: `${status.available.version} is available`, tone: 'news' };
  const when = checkedWhen(status.checked_at, nowMs);
  return when ? { text: `Up to date · last checked ${when}`, tone: 'muted' } : null;
}

/** What the page does about the last version it saw (`yoink.lastSeenVersion`). */
export type SeenDecision =
  /** Nothing stored yet: store the running version and say nothing. */
  | { kind: 'first' }
  /** The same version as last time. */
  | { kind: 'same' }
  /** Another version than last time (also an older one): tell the user once, then store it. */
  | { kind: 'updated'; from: string; to: string };

/** The decision for a stored last-seen version (null or "" when none) and the running version. */
export function seenDecision(stored: string | null, running: string): SeenDecision {
  const last = stored?.trim() ?? '';
  if (last === '') return { kind: 'first' };
  if (last === running.trim()) return { kind: 'same' };
  return { kind: 'updated', from: last, to: running.trim() };
}
