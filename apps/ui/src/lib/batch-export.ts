// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// Exporting several clips from the library (ui-spec 5.5), as pure functions: what one size
// means for all the clips, the lines of the export popover, and the texts of the selection
// bar while and after the clips are exported. No runtime imports, so
// `node src/lib/batch-export.test.ts` can check it as it is.

import type { BatchResult, ExportPlanRow } from './api/types';
import type { PresetId } from './export-presets';

/** `1 clip`, `3 clips`. */
export function clipsText(n: number): string {
  return n === 1 ? '1 clip' : `${n} clips`;
}

/** What one size means for the clips. */
export interface BatchSummary {
  /** Clips whose plan is not known yet. */
  pending: number;
  /** Clips that can be exported at this size. */
  fit: number;
  /** Clips the size cannot work for (too long for it). */
  tooLong: number;
  /** The estimated size of the clips that fit, together. */
  bytes: number;
}

/** One size over all the clips: `rows` holds each clip's plan row for it (null while unknown). */
export function summarize(rows: readonly (ExportPlanRow | null | undefined)[]): BatchSummary {
  const s: BatchSummary = { pending: 0, fit: 0, tooLong: 0, bytes: 0 };
  for (const r of rows) {
    if (!r) s.pending++;
    else if (r.ok) {
      s.fit++;
      s.bytes += r.plan.estimated_bytes;
    } else s.tooLong++;
  }
  return s;
}

export interface BatchLine {
  text: string;
  /** In --warn. */
  warn: boolean;
}

/** Line 2 of a size tile: empty while plans load or when every clip fits; else who does not. */
export function tileLine(s: BatchSummary, id: PresetId): BatchLine {
  if (id === 'full' || s.pending > 0 || s.tooLong === 0) return { text: '', warn: false };
  if (s.fit === 0) return { text: 'Too long', warn: true };
  return { text: `${s.tooLong} too long`, warn: true };
}

export interface BatchDetail extends BatchLine {
  /** At the right: the estimated size of everything exported; null when nothing is shown. */
  bytes: number | null;
}

/**
 * The detail line under the tiles for the selected size. `name` is the size as the tile shows
 * it (`20 MB`). Empty for Full quality, whose size is on its tile.
 */
export function detailLine(s: BatchSummary, id: PresetId, name: string): BatchDetail {
  if (s.pending > 0) return { text: 'Checking the clips…', warn: false, bytes: null };
  if (id === 'full') return { text: '', warn: false, bytes: null };
  if (s.fit === 0) {
    const text = s.tooLong === 1 ? `This clip is too long for ${name}.` : `These clips are too long for ${name}.`;
    return { text, warn: true, bytes: null };
  }
  if (s.tooLong > 0) {
    const verb = s.tooLong === 1 ? 'is' : 'are';
    return { text: `${clipsText(s.tooLong)} ${verb} too long for ${name} and left out.`, warn: true, bytes: s.bytes };
  }
  return { text: `Each clip at most ${name}`, warn: false, bytes: s.bytes };
}

/** The popover's action: `Export 3 clips`, or `Export` while none can be. */
export function exportLabel(count: number): string {
  return count > 0 ? `Export ${clipsText(count)}` : 'Export';
}

/** The note on clips edited in the editor; empty when none was. */
export function editedNote(edited: number): string {
  if (edited <= 0) return '';
  const verb = edited === 1 ? 'uses' : 'use';
  return `${clipsText(edited)} ${verb} the trim and sound set in the editor.`;
}

/** The note on selected files that cannot be read as clips; empty when there are none. */
export function unreadableNote(n: number): string {
  if (n <= 0) return '';
  return n === 1 ? '1 file that cannot be read is left out.' : `${n} files that cannot be read are left out.`;
}

/** The selection bar while exporting: `Exporting 2 of 5`. */
export function progressText(item: number, items: number): string {
  return `Exporting ${Math.min(items, item + 1)} of ${items}`;
}

/** 0..1 of the whole batch: the clips done and the part of the current one. */
export function batchFraction(item: number, items: number, fraction: number): number {
  if (items <= 0) return 0;
  const f = Number.isFinite(fraction) ? Math.min(1, Math.max(0, fraction)) : 0;
  return Math.min(1, Math.max(0, (item + f) / items));
}

/** What the selection bar says after a batch. */
export interface BatchOutcome {
  /** The first line in `label`. */
  headline: string;
  /** How much was saved, beside the headline; empty when nothing was. */
  size: number | null;
  /** `2 clips could not be exported`, in --warn; empty when all went well. */
  problem: string;
  saved: number;
  failed: number;
  /** Everything asked for was saved: the buddy cheers and the confetti flies. */
  success: boolean;
}

/** The outcome of a batch of `items` clips; null for a stop before anything was saved. */
export function outcome(results: readonly BatchResult[], items: number, canceled: boolean): BatchOutcome | null {
  let saved = 0;
  let failed = 0;
  let bytes = 0;
  for (const r of results) {
    if (r.ok) {
      saved++;
      bytes += r.bytes;
    } else failed++;
  }
  if (canceled && saved === 0 && failed === 0) return null;
  const problem = failed === 0 ? '' : `${clipsText(failed)} could not be exported`;
  const size = saved > 0 ? bytes : null;
  if (canceled) {
    const headline = saved > 0 ? `Stopped after ${clipsText(saved)}` : 'Export stopped';
    return { headline, size, problem, saved, failed, success: false };
  }
  if (saved === 0) return { headline: 'Nothing was exported', size, problem, saved, failed, success: false };
  if (failed === 0 && saved === items) return { headline: `Saved ${clipsText(saved)}`, size, problem, saved, failed, success: true };
  return { headline: `Saved ${saved} of ${clipsText(items)}`, size, problem, saved, failed, success: false };
}
