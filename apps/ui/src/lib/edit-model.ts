// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// A clip's edits as the editor holds them (ui-spec 6): the trim, the crop and one gain, mute and solo per
// lane, read from the stored edit state. Shared by the editor and by exporting several clips
// from the library, so both export a clip the same way. No runtime imports besides other pure
// modules, so `node src/lib/batch-export.test.ts` can check it as it is.

import type { Crop, EditState, EditorTrack, TrackRole } from './api/types';
import { normalizeCrop, type Size } from './crop.ts';

/** Shortest selection (s). */
export const MIN_SELECTION_S = 0.5;
export const GAIN_MIN_DB = -60;
export const GAIN_MAX_DB = 12;

export interface LaneEdit {
  gain_db: number;
  muted: boolean;
  solo: boolean;
}

/** The editable state, by lane (audio track position). Undo works on this. */
export interface EditModel {
  trim: { in_s: number; out_s: number } | null;
  /** null: the whole picture. */
  crop: Crop | null;
  lanes: LaneEdit[];
}

export const neutralLane = (): LaneEdit => ({ gain_db: 0, muted: false, solo: false });

/** A trim inside the clip and at least MIN_SELECTION_S long; null when it is the whole clip. */
export function normalizeTrim(trim: { in_s: number; out_s: number } | null, duration: number) {
  if (!trim) return null;
  const inS = Math.max(0, Math.min(trim.in_s, duration));
  const outS = Math.max(inS, Math.min(trim.out_s, duration));
  if (outS - inS < MIN_SELECTION_S) return null;
  if (inS <= 1e-3 && outS >= duration - 1e-3) return null;
  return { in_s: inS, out_s: outS };
}

/** Reads a stored edit state onto the clip's tracks (roles match lanes; others start neutral). */
export function modelFrom(tracks: readonly EditorTrack[], state: EditState, duration: number, size: Size): EditModel {
  const used = new Set<TrackRole>();
  const lanes = tracks.map((t) => {
    if (t.role === 'other' || used.has(t.role)) return neutralLane();
    used.add(t.role);
    const e = state.tracks.find((x) => x.role === t.role);
    return e ? { gain_db: e.gain_db, muted: e.muted, solo: e.solo } : neutralLane();
  });
  return { trim: normalizeTrim(state.trim, duration), crop: normalizeCrop(state.crop, size), lanes };
}

/** The model changes nothing: no trim, no crop, and every lane at 0 dB, not muted, not soloed. */
export function isUntouched(m: EditModel): boolean {
  return m.trim === null && m.crop === null && m.lanes.every((l) => l.gain_db === 0 && !l.muted && !l.solo);
}

/** Effective per-lane audibility: mute, solo (additive) and the silent bottom of the slider. */
export function audibleLanes(lanes: LaneEdit[]): boolean[] {
  const anySolo = lanes.some((l) => l.solo);
  return lanes.map((l) => !l.muted && (!anySolo || l.solo) && l.gain_db > GAIN_MIN_DB);
}
