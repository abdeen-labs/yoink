// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// Saving a trim and a crop into the clip file (ui-spec 6.3, D-65), as pure functions: whether it
// can be done now, and what the card says about it. No runtime imports besides other pure
// modules, so `node src/lib/clip-save.test.ts` can check it as it is.

import type { Crop, SavePlan, Trim } from './api/types';
import { sizeText, type Size } from './crop.ts';
import { formatDurationPrecise } from './format.ts';

export const SAVE_TIP = 'Save edited clip';

/** An earlier start than the trim's is mentioned from this many seconds on. */
const EARLY_NOTED_S = 0.05;

/** The edits that change a clip's file. */
export interface SaveEdits {
  trim: Trim | null;
  crop: Crop | null;
}

export interface SaveState {
  /** Yoink recorded the clip and it is in the clips folder. */
  canSave: boolean;
  edits: SaveEdits;
  /** An export or a share is running. */
  busy: boolean;
  /** FFmpeg can be used. */
  ffmpeg: boolean;
}

/** Why the edits cannot be saved now, or null when they can. */
export function saveBlocked(s: SaveState): string | null {
  if (!s.canSave) return 'Only clips recorded by Yoink can be saved here. Use Export instead.';
  if (s.busy) return 'Wait for the current operation to finish.';
  if (!s.edits.trim && !s.edits.crop) return 'Trim or crop the clip first.';
  if (s.edits.crop && !s.ffmpeg) return 'Saving a crop needs FFmpeg.';
  return null;
}

/** The card's title. */
export function saveTitle(e: SaveEdits): string {
  if (!e.crop) return 'Save trim';
  return e.trim ? 'Save trim and crop' : 'Save crop';
}

/** What each way to save does, for these edits. */
export function wayTexts(e: SaveEdits): { keep: string; lost: string } {
  if (!e.crop) return { keep: 'Saves the trimmed section', lost: 'Trimmed sections are deleted' };
  if (!e.trim) return { keep: 'Saves the cropped picture', lost: 'Everything outside the crop is deleted' };
  return { keep: 'Saves the trimmed and cropped part', lost: 'Trimmed sections and everything outside the crop are deleted' };
}

/** A value of the clip now and after the save. */
export interface Change {
  name: string;
  before: string;
  after: string;
}

export interface PlanText {
  changes: Change[];
  /** What to know about the save, or that there is nothing to save. */
  note: string | null;
}

/** What the card says about a plan for `edits` of a clip with a picture of `size`. */
export function planText(plan: SavePlan, edits: SaveEdits, size: Size): PlanText {
  const before = formatDurationPrecise(plan.duration_s);
  const length = { name: 'Clip length', before, after: formatDurationPrecise(plan.out_s - plan.in_s) };
  if (!plan.changes) {
    return {
      changes: [{ ...length, after: before }],
      note: 'Nothing to save: lossless trimming can only cut about once per second, and this trim is shorter than that. Trim a little more.',
    };
  }
  if (plan.encodes) {
    const picture = { name: 'Picture', before: sizeText(size), after: sizeText(plan) };
    return {
      changes: edits.trim ? [length, picture] : [picture],
      note: 'Cropping encodes the video again, so this can take a moment.',
    };
  }
  const early = (edits.trim?.in_s ?? 0) - plan.in_s;
  return {
    changes: [length],
    note: early >= EARLY_NOTED_S ? `Starts ${early.toFixed(1)} s before your trim point to keep original video quality.` : null,
  };
}
