// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// Checked table of share.ts, run by `npm run check` with Node's built-in type stripping
// (`node src/lib/share.test.ts`): no test framework, no dependency. Exits with an error at the
// first mismatch.

import type { BatchResult } from './api/types';
import { DEFAULT_SHARE_SIZE, parseShareSize, SHARE_SIZES, shareOutcome, shareProgressText } from './share.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

const ok = (item: number, bytes: number): BatchResult => ({ item, ok: true, output: `C:\\s\\${item}.mp4`, bytes });
const bad = (item: number, message: string): BatchResult => ({ item, ok: false, code: 'too_long', message, details: null });

// The sizes.
eq(
  SHARE_SIZES.map((s) => s.label),
  ['10 MB', '20 MB · Discord', '50 MB · Nitro Basic', '100 MB', 'Full quality'],
  'labels',
);
eq(SHARE_SIZES.some((s) => s.value === DEFAULT_SHARE_SIZE), true, 'the default is offered');
eq(parseShareSize(' 10MB '), '10mb', 'stored size');
eq(parseShareSize('full'), 'full', 'full quality');
eq(parseShareSize('custom:25'), DEFAULT_SHARE_SIZE, 'a size that is not offered');
eq(parseShareSize(null), DEFAULT_SHARE_SIZE, 'nothing stored');

// While the copies are made.
eq(shareProgressText(0, 1), 'Getting it ready', 'one clip');
eq(shareProgressText(1, 5), 'Getting 2 of 5 ready', 'several clips');
eq(shareProgressText(5, 5), 'Getting 5 of 5 ready', 'never past the last');

// Afterwards.
eq(
  shareOutcome([ok(0, 19)], 1, false, true, null),
  { size: 19, saved: 1, failed: 0, success: true, headline: 'Ready to paste', problem: '' },
  'one clip',
);
eq(shareOutcome([ok(0, 4), ok(1, 5)], 2, false, true, null)?.headline, '2 clips ready to paste', 'two clips');
eq(
  shareOutcome([bad(0, 'Too long for this size.')], 1, false, false, null),
  { size: null, saved: 0, failed: 1, success: false, headline: 'This clip could not be shared', problem: 'Too long for this size.' },
  'one clip that fails says why',
);
eq(shareOutcome([bad(0, 'a'), bad(1, 'b')], 2, false, false, null)?.headline, 'Nothing could be shared', 'all fail');
const some = shareOutcome([ok(0, 4), bad(1, 'b')], 2, false, true, null);
eq([some?.headline, some?.problem, some?.success], ['1 of 2 clips ready to paste', '1 clip could not be made ready', false], 'some fail');
const busy = shareOutcome([ok(0, 4)], 1, false, false, 'The clipboard is in use.');
eq([busy?.headline, busy?.problem, busy?.success], ['Could not copy to the clipboard', 'The clipboard is in use.', false], 'clipboard in use');
eq(shareOutcome([ok(0, 4)], 2, true, false, null), null, 'stopped: nothing to say');

console.log(`share.ts: ${checks} checks passed`);
