// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// Saving a trim into the clip file (ui-spec 6.3, D-65), as pure functions: whether it can be
// done now, and what the card says about it. No runtime imports besides other pure modules, so
// `node src/lib/trim-save.test.ts` can check it as it is.

import type { TrimPlan } from './api/types';
import { formatDurationPrecise } from './format.ts';

export const SAVE_TIP = 'Save the trimmed clip';

/** An earlier start than the trim's is mentioned from this many seconds on. */
const EARLY_NOTED_S = 0.05;

export interface SaveState {
  /** Yoink recorded the clip and it is in the clips folder. */
  canTrim: boolean;
  /** Something is trimmed off. */
  trimmed: boolean;
  /** An export, a share or another save is running. */
  busy: boolean;
}

/** Why the trim cannot be saved now, or null when it can. */
export function saveBlocked(s: SaveState): string | null {
  if (!s.canTrim) return 'Only clips Yoink recorded can be saved here. Export this one instead.';
  if (s.busy) return 'Wait for the clip that is being saved.';
  if (!s.trimmed) return 'Trim the clip first';
  return null;
}

export interface PlanText {
  /** Length now and after. */
  before: string;
  after: string;
  /** Why the clip starts before the trim does, or that there is nothing to save. */
  note: string | null;
}

/** What the card says about a plan for a trim that starts at `inS`. */
export function planText(plan: TrimPlan, inS: number): PlanText {
  const before = formatDurationPrecise(plan.duration_s);
  if (!plan.changes) {
    return {
      before,
      after: before,
      note: 'There is nothing to save: a clip can only be cut about once a second, and this trim is shorter than that. Trim a little more.',
    };
  }
  const early = inS - plan.in_s;
  return {
    before,
    after: formatDurationPrecise(plan.out_s - plan.in_s),
    note:
      early >= EARLY_NOTED_S
        ? `It starts ${early.toFixed(1)} s before your trim, so the picture keeps its full quality.`
        : null,
  };
}
