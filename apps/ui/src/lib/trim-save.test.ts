// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// Checks of trim-save.ts, run by `npm run check` with Node's type stripping.

import { planText, saveBlocked } from './trim-save.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

const ready = { canTrim: true, trimmed: true, busy: false };
eq(saveBlocked(ready), null, 'a trimmed clip can be saved');
eq(saveBlocked({ ...ready, trimmed: false })?.startsWith('Trim the clip first'), true, 'nothing trimmed');
eq(saveBlocked({ ...ready, busy: true })?.startsWith('Wait'), true, 'something else runs');
eq(saveBlocked({ canTrim: false, trimmed: false, busy: true })?.startsWith('Only clips Yoink recorded'), true, 'not a Yoink clip');

const plan = { in_s: 3, out_s: 13.5, duration_s: 30.6, changes: true };
eq(planText(plan, 3.42), {
  before: '0:30.60',
  after: '0:10.50',
  note: 'It starts 0.4 s before your trim, so the picture keeps its full quality.',
}, 'an earlier start is told');
eq(planText(plan, 3.01).note, null, 'a frame or two earlier is not worth a line');
const whole = planText({ in_s: 0, out_s: 30.6, duration_s: 30.6, changes: false }, 0.7);
eq([whole.after, whole.note?.startsWith('There is nothing to save')], ['0:30.60', true], 'nothing would change');

console.log(`trim-save: ${checks} checks passed`);
