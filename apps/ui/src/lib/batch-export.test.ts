// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// Checked table of batch-export.ts and edit-model.ts, run by `npm run check` with Node's
// built-in type stripping (`node src/lib/batch-export.test.ts`): no test framework, no
// dependency. Exits with an error at the first mismatch.

import type { BatchResult, EditorTrack, ExportPlanRow } from './api/types';
import {
  batchFraction,
  clipsText,
  detailLine,
  editedNote,
  exportLabel,
  outcome,
  progressText,
  summarize,
  tileLine,
  unreadableNote,
} from './batch-export.ts';
import { isUntouched, modelFrom } from './edit-model.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

function fits(bytes: number): ExportPlanRow {
  return {
    ok: true,
    plan: {
      file_copy: false,
      video: { copy: false, width: 1280, height: 720, fps: 30, bitrate_bps: 2_000_000, encoder: 'libx264', two_pass: true },
      audio: { copy: false, mix_to_one: true, bitrate_bps: 128_000, tracks: 1 },
      in_s: 0,
      out_s: 30,
      duration_s: 30,
      estimated_bytes: bytes,
    },
  };
}
const tooLong: ExportPlanRow = { ok: false, code: 'too_long', message: 'Too long for this size.' };

eq(clipsText(1), '1 clip', 'one clip');
eq(clipsText(0), '0 clips', 'no clips');
eq(clipsText(12), '12 clips', 'clips');

// One size over several clips.
const all = summarize([fits(19_000_000), fits(18_500_000), fits(4_000_000)]);
eq(all, { pending: 0, fit: 3, tooLong: 0, bytes: 41_500_000 }, 'every clip fits');
const some = summarize([fits(9_000_000), tooLong, tooLong]);
eq(some, { pending: 0, fit: 1, tooLong: 2, bytes: 9_000_000 }, 'some are too long');
const none = summarize([tooLong, tooLong]);
const loading = summarize([fits(1), null, undefined]);
eq(loading.pending, 2, 'unknown plans are pending');

// Tiles: quiet unless a clip is left out.
eq(tileLine(all, '20mb'), { text: '', warn: false }, 'tile, all fit');
eq(tileLine(some, '10mb'), { text: '2 too long', warn: true }, 'tile, some too long');
eq(tileLine(none, '10mb'), { text: 'Too long', warn: true }, 'tile, none fit');
eq(tileLine(loading, '10mb'), { text: '', warn: false }, 'tile, loading');
eq(tileLine(none, 'full'), { text: '', warn: false }, 'full quality never warns on its tile');

// The detail line.
eq(detailLine(all, '20mb', '20 MB'), { text: 'Up to 20 MB per clip', warn: false, bytes: 41_500_000 }, 'detail, all fit');
eq(
  detailLine(some, '10mb', '10 MB'),
  { text: '2 clips are too long for 10 MB and will be skipped.', warn: true, bytes: 9_000_000 },
  'detail, some too long',
);
eq(
  detailLine(summarize([fits(1), tooLong]), '10mb', '10 MB'),
  { text: '1 clip is too long for 10 MB and will be skipped.', warn: true, bytes: 1 },
  'detail, one too long',
);
eq(detailLine(none, '10mb', '10 MB'), { text: 'These clips are too long for 10 MB.', warn: true, bytes: null }, 'detail, none fit');
eq(detailLine(summarize([tooLong]), '10mb', '10 MB').text, 'This clip is too long for 10 MB.', 'detail, the only clip too long');
eq(detailLine(loading, '20mb', '20 MB'), { text: 'Checking clips…', warn: false, bytes: null }, 'detail, loading');
eq(detailLine(all, 'full', 'Full quality'), { text: '', warn: false, bytes: null }, 'detail, full quality');

eq(exportLabel(3), 'Export 3 clips', 'action');
eq(exportLabel(1), 'Export 1 clip', 'action, one');
eq(exportLabel(0), 'Export', 'action, none');
eq(editedNote(0), '', 'no edited clips');
eq(editedNote(1), '1 clip uses your saved trim, crop, and audio edits.', 'one edited clip');
eq(editedNote(2), '2 clips use your saved trim, crop, and audio edits.', 'edited clips');
eq(unreadableNote(0), '', 'nothing unreadable');
eq(unreadableNote(1), '1 unreadable file will be skipped.', 'one unreadable');
eq(unreadableNote(3), '3 unreadable files will be skipped.', 'unreadable files');

// Progress over the whole batch.
eq(progressText(0, 5), 'Exporting 1 of 5', 'first clip');
eq(progressText(4, 5), 'Exporting 5 of 5', 'last clip');
eq(batchFraction(0, 4, 0), 0, 'start');
eq(batchFraction(1, 4, 0.5), 0.375, 'middle of the second clip');
eq(batchFraction(3, 4, 1), 1, 'end');
eq(batchFraction(2, 4, Number.NaN), 0.5, 'a fraction that is not a number counts as 0');
eq(batchFraction(0, 0, 0.5), 0, 'no items');

// The outcome.
const ok = (item: number, bytes: number): BatchResult => ({ item, ok: true, output: `C:\\x\\${item}.mp4`, bytes });
const bad = (item: number): BatchResult => ({ item, ok: false, code: 'ffmpeg_failed', message: 'FFmpeg failed.', details: null });
eq(outcome([ok(0, 10), ok(1, 20), ok(2, 30)], 3, false), {
  headline: 'Saved 3 clips',
  size: 60,
  problem: '',
  saved: 3,
  failed: 0,
  success: true,
}, 'all saved');
eq(outcome([ok(0, 10), bad(1), ok(2, 30)], 3, false), {
  headline: 'Saved 2 of 3 clips',
  size: 40,
  problem: '1 clip could not be exported',
  saved: 2,
  failed: 1,
  success: false,
}, 'one failed');
eq(outcome([bad(0), bad(1)], 2, false), {
  headline: 'No clips were exported',
  size: null,
  problem: '2 clips could not be exported',
  saved: 0,
  failed: 2,
  success: false,
}, 'all failed');
eq(outcome([ok(0, 10)], 3, true)?.headline, 'Stopped after 1 clip', 'stopped after one');
eq(outcome([bad(0)], 3, true)?.headline, 'Export stopped', 'stopped after a failure');
eq(outcome([], 3, true), null, 'stopped before anything was saved');

// Saved edits as the editor reads them.
const tracks: EditorTrack[] = [
  { index: 1, role: 'game', name: 'Game', channels: 2, sample_rate: 48000, empty: false },
  { index: 2, role: 'comms', name: 'Comms', channels: 2, sample_rate: 48000, empty: false },
  { index: 3, role: 'mic', name: 'Mic', channels: 2, sample_rate: 48000, empty: true },
];
const stored = {
  version: 1,
  clip_id: 'x',
  trim: { in_s: 2, out_s: 12 },
  crop: { x: 656, y: 0, width: 608, height: 1080 },
  tracks: [
    { role: 'comms' as const, gain_db: -6, muted: false, solo: false },
    { role: 'mic' as const, gain_db: 0, muted: true, solo: false },
  ],
};
const hd = { width: 1920, height: 1080 };
const model = modelFrom(tracks, stored, 30, hd);
eq(model, {
  trim: { in_s: 2, out_s: 12 },
  crop: { x: 656, y: 0, width: 608, height: 1080 },
  lanes: [
    { gain_db: 0, muted: false, solo: false },
    { gain_db: -6, muted: false, solo: false },
    { gain_db: 0, muted: true, solo: false },
  ],
}, 'stored edits are read onto the lanes by role');
eq(isUntouched(model), false, 'an edited clip');
eq(isUntouched(modelFrom(tracks, { version: 1, clip_id: 'x', trim: { in_s: 0, out_s: 30 }, crop: null, tracks: [] }, 30, hd)), true, 'a trim of the whole clip is no trim');
eq(modelFrom(tracks, { version: 1, clip_id: 'x', trim: { in_s: 5, out_s: 5.2 }, crop: null, tracks: [] }, 30, hd).trim, null, 'a trim too short is dropped');
eq(isUntouched({ ...modelFrom(tracks, { ...stored, trim: null, tracks: [] }, 30, hd) }), false, 'a crop alone is an edit');

console.log(`batch-export: ${checks} checks passed`);
