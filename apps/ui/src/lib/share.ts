// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// Sharing clips without an export (ui-spec 5.6, D-61), as pure functions: the sizes a copy can
// have, and what the bar says while and after the copies are made. No runtime imports besides
// other pure modules, so `node src/lib/share.test.ts` can check it as it is.

import type { BatchResult } from './api/types';
import { clipsText, type BatchOutcome } from './batch-export.ts';
import { PRESET_ROWS, type PresetId } from './export-presets.ts';

/** What Share does, in its tooltip. */
export const SHARE_TIP = 'Make a small copy to paste into a chat. Nothing is added to your exports.';

export type ShareSize = Extract<PresetId, '10mb' | '20mb' | '50mb' | '100mb' | 'full'>;

/** The size when nothing (or nothing valid) is stored: the free Discord limit. */
export const DEFAULT_SHARE_SIZE: ShareSize = '20mb';

const SIZES: readonly ShareSize[] = ['10mb', '20mb', '50mb', '100mb', 'full'];

/** The sizes offered, smallest first, named like the export tiles: `20 MB · Discord`. */
export const SHARE_SIZES: readonly { value: ShareSize; label: string }[] = SIZES.map((value) => {
  const row = PRESET_ROWS.find((r) => r.id === value);
  const name = row?.name ?? value;
  return { value, label: row?.tag ? `${name} · ${row.tag}` : name };
});

/** Reads `export.share_preset`. */
export function parseShareSize(s: string | null | undefined): ShareSize {
  const v = (s ?? '').trim().toLowerCase();
  return SIZES.find((x) => x === v) ?? DEFAULT_SHARE_SIZE;
}

/** The bar while the copies are made: `Getting it ready`, `Getting 2 of 5 ready`. */
export function shareProgressText(item: number, items: number): string {
  return items <= 1 ? 'Getting it ready' : `Getting ${Math.min(items, item + 1)} of ${items} ready`;
}

/** The outcome of sharing `items` clips; null for a stop (nothing was put on the clipboard). */
export function shareOutcome(
  results: readonly BatchResult[],
  items: number,
  canceled: boolean,
  copied: boolean,
  copyError: string | null,
): BatchOutcome | null {
  if (canceled) return null;
  let saved = 0;
  let bytes = 0;
  const messages: string[] = [];
  for (const r of results) {
    if (r.ok) {
      saved++;
      bytes += r.bytes;
    } else messages.push(r.message);
  }
  const failed = messages.length;
  const base = { size: saved > 0 ? bytes : null, saved, failed, success: false };
  if (saved === 0) {
    // One clip: the bar gives the reason itself.
    if (items === 1) return { ...base, headline: 'This clip could not be shared', problem: messages[0] ?? '' };
    return { ...base, headline: 'Nothing could be shared', problem: `${clipsText(failed)} could not be made ready` };
  }
  if (!copied) return { ...base, size: null, headline: 'Could not copy to the clipboard', problem: copyError ?? '' };
  if (failed > 0) {
    return { ...base, headline: `${saved} of ${clipsText(items)} ready to paste`, problem: `${clipsText(failed)} could not be made ready` };
  }
  return { ...base, headline: items === 1 ? 'Ready to paste' : `${clipsText(saved)} ready to paste`, problem: '', success: true };
}
