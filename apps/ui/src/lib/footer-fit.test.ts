// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Checks of footer-fit.ts, run by `npm run check` with Node's type stripping.

import { hintsThatFit } from './footer-fit.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

const base = { left: 170, right: 50, hints: [70, 70, 90], hintGap: 4, minGap: 16 };

// All three: 238 wide; each side needs 170 + 16 = 186, so 186 * 2 + 238 = 610.
eq(hintsThatFit({ ...base, width: 900 }), 3, 'wide footer shows every hint');
eq(hintsThatFit({ ...base, width: 610 }), 3, 'exactly 16 px from the selection text');
eq(hintsThatFit({ ...base, width: 609 }), 2, 'one pixel less drops the last hint');
// Two: 144 wide, needs 186 * 2 + 144 = 516.
eq(hintsThatFit({ ...base, width: 516 }), 2, 'two hints fit');
eq(hintsThatFit({ ...base, width: 515 }), 1, 'then the second goes');
// One: 70 wide, needs 442.
eq(hintsThatFit({ ...base, width: 441 }), 0, 'then the first');
eq(hintsThatFit({ ...base, width: 100 }), 0, 'never negative');
// The right side decides when it is the wider one.
eq(hintsThatFit({ ...base, left: 10, right: 170, width: 609 }), 2, 'the size on the right counts too');
eq(hintsThatFit({ ...base, hints: [], width: 900 }), 0, 'no hints');

console.log(`footer-fit: ${checks} checks passed`);
