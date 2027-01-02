// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// Checks of clip-save.ts, run by `npm run check` with Node's type stripping.

import { planText, saveBlocked, saveTitle } from './clip-save.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

const hd = { width: 1920, height: 1080 };
const trim = { in_s: 3.42, out_s: 13.5 };
const crop = { x: 656, y: 0, width: 608, height: 1080 };
const none = { trim: null, crop: null };

const ready = { canSave: true, edits: { trim, crop: null }, busy: false, ffmpeg: true };
eq(saveBlocked(ready), null, 'a trimmed clip can be saved');
eq(saveBlocked({ ...ready, edits: { trim: null, crop } }), null, 'a cropped clip can be saved');
eq(saveBlocked({ ...ready, ffmpeg: false }), null, 'a trim needs no FFmpeg');
eq(saveBlocked({ ...ready, edits: { trim, crop }, ffmpeg: false })?.includes('FFmpeg'), true, 'a crop does');
eq(saveBlocked({ ...ready, edits: none })?.startsWith('Trim or crop'), true, 'nothing edited');
eq(saveBlocked({ ...ready, busy: true })?.startsWith('Wait'), true, 'something else runs');
eq(saveBlocked({ canSave: false, edits: none, busy: true, ffmpeg: false })?.startsWith('Only clips recorded by Yoink'), true, 'not a Yoink clip');

eq([saveTitle({ trim, crop: null }), saveTitle({ trim: null, crop }), saveTitle({ trim, crop })], ['Save trim', 'Save crop', 'Save trim and crop'], 'titles');

const plan = { in_s: 3, out_s: 13.5, duration_s: 30.6, ...hd, encodes: false, changes: true };
eq(planText(plan, { trim, crop: null }, hd), {
  changes: [{ name: 'Clip length', before: '0:30.60', after: '0:10.50' }],
  note: 'Starts 0.4 s before your trim point to keep original video quality.',
}, 'an earlier start is told');
eq(planText(plan, { trim: { in_s: 3.01, out_s: 13.5 }, crop: null }, hd).note, null, 'a frame or two earlier is not worth a line');
const whole = planText({ ...plan, in_s: 0, out_s: 30.6, changes: false }, { trim: { in_s: 0.7, out_s: 30.6 }, crop: null }, hd);
eq([whole.changes[0]?.after, whole.note?.startsWith('Nothing to save')], ['0:30.60', true], 'nothing would change');

const cropped = { ...plan, in_s: 3.42, width: 608, encodes: true };
const both = planText(cropped, { trim, crop }, hd);
eq(both.changes, [
  { name: 'Clip length', before: '0:30.60', after: '0:10.08' },
  { name: 'Resolution', before: '1920 × 1080', after: '608 × 1080' },
], 'a trim and a crop');
eq(planText({ ...cropped, in_s: 0, out_s: 30.6 }, { trim: null, crop }, hd).changes.map((c) => c.name), ['Resolution'], 'a crop alone leaves the length');

console.log(`clip-save: ${checks} checks passed`);
