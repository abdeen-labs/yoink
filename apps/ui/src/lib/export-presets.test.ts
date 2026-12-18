// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Checked table of export-presets.ts, run by `npm run check` with Node's built-in type
// stripping (`node src/lib/export-presets.test.ts`): no test framework, no dependency. Exits
// with an error at the first mismatch.

import type { ExportPlan, ExportPlanRow } from './api/types';
import {
  defaultFileName,
  detailLine,
  formatVideoBitrate,
  lastLines,
  parsePresetString,
  percentText,
  planLine,
  presetFor,
  presetString,
  shortPlan,
  PRESET_ROWS,
  stageText,
  trackMixes,
} from './export-presets.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

// Preset strings <-> choices <-> the backend's Preset. Decimal sizes.
const presetTable: [string, string, unknown][] = [
  ['full', 'full', { kind: 'full_quality', keep_tracks: true }],
  ['10mb', '10mb', { kind: 'target_size', bytes: 10_000_000 }],
  ['20mb', '20mb', { kind: 'target_size', bytes: 20_000_000 }],
  ['50mb', '50mb', { kind: 'target_size', bytes: 50_000_000 }],
  ['100mb', '100mb', { kind: 'target_size', bytes: 100_000_000 }],
  ['1gb', '1gb', { kind: 'target_size', bytes: 1_000_000_000 }],
  ['custom:25', 'custom:25', { kind: 'target_size', bytes: 25_000_000 }],
  ['custom:1', 'custom:1', { kind: 'target_size', bytes: 1_000_000 }],
  ['custom:10000', 'custom:10000', { kind: 'target_size', bytes: 10_000_000_000 }],
  ['custom:0', 'custom:1', { kind: 'target_size', bytes: 1_000_000 }],
  ['custom:20000', 'custom:10000', { kind: 'target_size', bytes: 10_000_000_000 }],
  ['  20MB ', '20mb', { kind: 'target_size', bytes: 20_000_000 }],
  ['', '20mb', { kind: 'target_size', bytes: 20_000_000 }],
  ['custom', '20mb', { kind: 'target_size', bytes: 20_000_000 }],
  ['custom:abc', '20mb', { kind: 'target_size', bytes: 20_000_000 }],
  ['5mb', '20mb', { kind: 'target_size', bytes: 20_000_000 }],
];
for (const [stored, back, preset] of presetTable) {
  const c = parsePresetString(stored);
  eq(presetString(c), back, `round trip of ${JSON.stringify(stored)}`);
  eq(presetFor(c.id, c.customMb, true), preset, `preset of ${JSON.stringify(stored)}`);
}
eq(presetFor('full', 25, false), { kind: 'full_quality', keep_tracks: false }, 'full, mixed');
eq(parsePresetString(null), { id: '20mb', customMb: 25 }, 'nothing stored');
eq(
  PRESET_ROWS.map((r) => r.id),
  ['full', '10mb', '20mb', '50mb', '100mb', '1gb', 'custom'],
  'row order',
);

// File names follow the preset.
const nameTable: [Parameters<typeof defaultFileName>, string][] = [
  [['Clip', '20mb', 25], 'Clip 20MB'],
  [['Clip', '1gb', 25], 'Clip 1GB'],
  [['Clip', '100mb', 25], 'Clip 100MB'],
  [['Clip', 'custom', 25], 'Clip 25MB'],
  [['Clip', 'custom', 7], 'Clip 7MB'],
  [['Clip', 'full', 25], 'Clip export'],
];
for (const [args, expected] of nameTable) eq(defaultFileName(...args), expected, `name ${args.join(' ')}`);

// Bitrates: kbps under 1 Mbps, one decimal under 100 Mbps, none from 100.
const bitrateTable: [number, string][] = [
  [850_000, '850 kbps'],
  [999_400, '999 kbps'],
  [1_000_000, '1.0 Mbps'],
  [2_400_000, '2.4 Mbps'],
  [5_049_000, '5.0 Mbps'],
  [12_600_000, '12.6 Mbps'],
  [99_960_000, '100 Mbps'],
  [120_400_000, '120 Mbps'],
];
for (const [bps, expected] of bitrateTable) eq(formatVideoBitrate(bps), expected, `bitrate ${bps}`);

// Second lines.
interface PlanShape {
  copy?: boolean;
  height?: number;
  fps?: number;
  bps?: number;
  tracks?: number;
}
function plan(p: PlanShape): ExportPlanRow {
  const full: ExportPlan = {
    file_copy: false,
    video: {
      copy: p.copy ?? false,
      width: 0,
      height: p.height ?? 1080,
      fps: p.fps ?? 60,
      bitrate_bps: p.bps ?? 0,
      encoder: 'libx264',
      two_pass: true,
    },
    audio: { copy: false, mix_to_one: true, bitrate_bps: 128_000, tracks: p.tracks ?? 1 },
    in_s: 0,
    out_s: 30,
    duration_s: 30,
    estimated_bytes: 0,
  };
  return { ok: true, plan: full };
}
const tooLong = 'Too long for this size. Trim the clip to 42.0 s or less.';
const lineTable: [Parameters<typeof planLine>, { text: string; warn: boolean }][] = [
  [[null, '20mb', true], { text: '', warn: false }],
  [[plan({ height: 720, fps: 30, bps: 2_400_000 }), '10mb', true], { text: '720p30 · 2.4 Mbps', warn: false }],
  [[plan({ height: 1080, fps: 59.94, bps: 12_600_000 }), '50mb', true], { text: '1080p60 · 12.6 Mbps', warn: false }],
  [[plan({ copy: true }), '100mb', true], { text: 'Fits already · video copied', warn: false }],
  [[plan({ copy: true, tracks: 3 }), 'full', true], { text: 'Original video · 3 separate tracks', warn: false }],
  [[plan({ copy: true, tracks: 1 }), 'full', true], { text: 'Original video · 1 track', warn: false }],
  [[plan({ copy: true, tracks: 1 }), 'full', false], { text: 'Original video · mixed to one track', warn: false }],
  [[{ ok: false, code: 'too_long', message: tooLong }, '10mb', true], { text: tooLong, warn: true }],
];
for (const [args, expected] of lineTable) eq(planLine(...args), expected, `line ${JSON.stringify(args[0])}`);

// Short plans (a tile's line 2): before the first separator; no separator; loading; too long.
const shortTable: [{ text: string; warn: boolean }, { text: string; warn: boolean }][] = [
  [{ text: '720p30 · 2.4 Mbps', warn: false }, { text: '720p30', warn: false }],
  [{ text: 'Fits already · video copied', warn: false }, { text: 'Fits already', warn: false }],
  [{ text: 'a · b · c', warn: false }, { text: 'a', warn: false }],
  [{ text: '1080p60', warn: false }, { text: '1080p60', warn: false }],
  [{ text: '', warn: false }, { text: '', warn: false }],
  [{ text: tooLong, warn: true }, { text: 'Too long', warn: true }],
];
for (const [line, expected] of shortTable) eq(shortPlan(line), expected, `short plan of ${JSON.stringify(line)}`);
eq(shortPlan(planLine(null, '10mb', true)), { text: '', warn: false }, 'short plan while loading');

// The detail line of the selected size.
const sized = (bytes: number, fileCopy: boolean): ExportPlanRow => {
  const r = plan({ height: 1080, fps: 30, bps: 5_000_000 });
  if (r.ok) {
    r.plan.estimated_bytes = bytes;
    r.plan.file_copy = fileCopy;
  }
  return r;
};
eq(
  detailLine(sized(19_400_000, false), '20mb', true),
  { text: '1080p30 · 5.0 Mbps', warn: false, bytes: 19_400_000, exact: false },
  'detail, encoded',
);
eq(detailLine(sized(9_000_000, true), '100mb', true).exact, true, 'detail, file copied');
eq(
  detailLine({ ok: false, code: 'too_long', message: tooLong }, '10mb', true),
  { text: tooLong, warn: true, bytes: null, exact: false },
  'detail, too long',
);
eq(detailLine(sized(1, false), 'full', true), { text: '', warn: false, bytes: null, exact: false }, 'detail, full');
eq(detailLine(null, '20mb', true), { text: '', warn: false, bytes: null, exact: false }, 'detail, loading');

// Stage texts.
eq(stageText({ kind: 'copying' }), 'Copying', 'copying');
eq(stageText({ kind: 'mixing' }), 'Mixing audio', 'mixing');
eq(stageText({ kind: 'encoding', pass: 1, passes: 1 }), 'Encoding', 'one pass');
eq(stageText({ kind: 'encoding', pass: 1, passes: 2 }), 'Encoding, pass 1 of 2', 'pass 1');
eq(stageText({ kind: 'encoding', pass: 2, passes: 2 }), 'Encoding, pass 2 of 2', 'pass 2');
eq(stageText({ kind: 'retrying', attempt: 1, over_percent: 3.2 }), '3 % over target, encoding again', 'retry');
eq(stageText({ kind: 'retrying', attempt: 1, over_percent: 0.4 }), '0.4 % over target, encoding again', 'small retry');
eq(stageText({ kind: 'finishing' }), 'Finishing', 'finishing');
eq(
  [0, 0.004, 0.42, 0.999, 1, 1.5, NaN].map(percentText),
  ['0 %', '0 %', '42 %', '99 %', '100 %', '100 %', '0 %'],
  'percent',
);

// The mix sent to the backend: mute, and silence by another lane's solo.
const lanes = [
  { gain_db: 3.5, muted: false, solo: false },
  { gain_db: 0, muted: true, solo: false },
  { gain_db: -6, muted: false, solo: false },
];
eq(
  trackMixes(lanes, [0, 1, 2]),
  [
    { index: 0, gain_db: 3.5, muted: false },
    { index: 1, gain_db: 0, muted: true },
    { index: 2, gain_db: -6, muted: false },
  ],
  'mute',
);
eq(
  trackMixes(
    lanes.map((l, i) => ({ ...l, solo: i === 2 })),
    [0, 1, 2],
  ).map((t) => t.muted),
  [true, true, false],
  'solo',
);

// FFmpeg output tail and folder display.
eq(lastLines('a\nb\nc\n\n', 2), 'b\nc', 'last lines');
eq(lastLines('x\r\ny', 12), 'x\ny', 'crlf');

console.log(`export-presets: ${checks} checks passed`);
