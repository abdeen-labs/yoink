// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Checks of update-format.ts, run by `npm run check` with Node's type stripping. Times are built
// in local time, so the checks hold in any time zone.

import type { UpdateStatus } from './api/types';
import { aboutState, checkedWhen, megabytes, progressFraction, progressLine, seenDecision } from './update-format.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

// ---------------------------------------------------------------------------------------------
// Megabytes and progress

eq(megabytes(12_400_000), '12', 'whole megabytes');
eq(megabytes(34_600_000), '35', 'rounded');
eq(megabytes(400_000), '0.4', 'below 1 MB: one decimal');
eq(megabytes(0), '0', 'nothing yet');
eq(megabytes(-5), '0', 'negative');
eq(megabytes(Number.NaN), '0', 'not a number');

eq(progressLine({ received: 12_000_000, total: 34_000_000 }), 'Downloading… 12 of 34 MB', 'with a total');
eq(progressLine({ received: 12_000_000, total: null }), 'Downloading… 12 MB', 'without a total');
eq(progressLine({ received: 0, total: 0 }), 'Downloading… 0 MB', 'a zero total counts as unknown');
eq(progressLine(null), 'Downloading…', 'no progress yet');

eq(progressFraction({ received: 17, total: 34 }), 0.5, 'half');
eq(progressFraction({ received: 50, total: 34 }), 1, 'clamped');
eq(progressFraction({ received: 5, total: null }), null, 'unknown total');
eq(progressFraction(null), null, 'no progress');

// ---------------------------------------------------------------------------------------------
// Last checked

const now = new Date(2026, 11, 18, 16, 30).getTime();
const iso = (y: number, m: number, d: number, h: number, min: number) => new Date(y, m, d, h, min).toISOString();

eq(checkedWhen(iso(2026, 11, 18, 14, 2), now), 'today at 14:02', 'today');
eq(checkedWhen(iso(2026, 11, 17, 9, 5), now), 'yesterday at 09:05', 'yesterday');
eq(checkedWhen(iso(2026, 11, 14, 9, 5), now), 'on 14 December', 'this year');
eq(checkedWhen(iso(2025, 11, 31, 23, 59), now), 'on 31 December 2025', 'another year');
eq(checkedWhen(iso(2026, 0, 1, 0, 0), new Date(2026, 0, 2, 8, 0).getTime()), 'yesterday at 00:00', 'yesterday across a month');
eq(checkedWhen(null, now), null, 'never');
eq(checkedWhen('not a time', now), null, 'unreadable');

// ---------------------------------------------------------------------------------------------
// The About line

function status(over: Partial<UpdateStatus>): UpdateStatus {
  return {
    channel: 'installed',
    current: '0.1.0',
    phase: 'idle',
    available: null,
    checked_at: null,
    error: null,
    progress: null,
    ...over,
  };
}

const available = { version: '0.2.0', notes: '', published: null };

eq(aboutState(null, now), null, 'no status yet');
eq(aboutState(status({ channel: 'off', checked_at: iso(2026, 11, 18, 14, 2) }), now), null, 'off copy');
eq(aboutState(status({}), now), null, 'never checked');
eq(aboutState(status({ checked_at: iso(2026, 11, 18, 14, 2) }), now), { text: 'Up to date · last checked today at 14:02', tone: 'muted' }, 'up to date');
eq(aboutState(status({ phase: 'checking' }), now), { text: 'Checking…', tone: 'muted' }, 'checking');
eq(aboutState(status({ available }), now), { text: '0.2.0 is available', tone: 'news' }, 'available');
eq(aboutState(status({ channel: 'portable', available }), now), { text: '0.2.0 is available', tone: 'news' }, 'available, portable');
eq(
  aboutState(status({ available, error: 'GitHub could not be reached.' }), now),
  { text: 'GitHub could not be reached.', tone: 'err' },
  'the error wins over the version',
);
eq(
  aboutState(status({ phase: 'downloading', available, progress: { received: 3e6, total: 30e6 } }), now),
  { text: 'Downloading… 3 of 30 MB', tone: 'muted' },
  'downloading',
);
eq(aboutState(status({ phase: 'installing', available }), now), { text: 'Installing…', tone: 'muted' }, 'installing');

// ---------------------------------------------------------------------------------------------
// After an update

eq(seenDecision(null, '0.1.0'), { kind: 'first' }, 'nothing stored: first time');
eq(seenDecision('', '0.1.0'), { kind: 'first' }, 'empty value: first time');
eq(seenDecision('  ', '0.1.0'), { kind: 'first' }, 'blank value: first time');
eq(seenDecision('0.1.0', '0.1.0'), { kind: 'same' }, 'same version');
eq(seenDecision('0.1.0', '0.2.0'), { kind: 'updated', from: '0.1.0', to: '0.2.0' }, 'updated');
eq(seenDecision('0.3.0', '0.2.0'), { kind: 'updated', from: '0.3.0', to: '0.2.0' }, 'a downgrade also differs');

console.log(`update-format: ${checks} checks passed`);
