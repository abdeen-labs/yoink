// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// The export panel's presets and texts (ui-spec 7 and 7.1), as pure functions: the rows, the
// stored preset strings, the backend's Preset, the second line of a row, file names, stage
// texts and the track mix sent to the backend. Sizes are decimal (D-29): 10 MB is 10,000,000
// bytes. No runtime imports, so `node src/lib/export-presets.test.ts` can check it as it is.

import type { ExportPlanRow, ExportPreset, ExportStage, TrackMix } from './api/types';

export type PresetId = 'full' | '10mb' | '20mb' | '50mb' | '100mb' | '1gb' | 'custom';

export interface PresetRowDef {
  id: PresetId;
  /** Shown in `label`. */
  name: string;
  /** A Chip after the name. */
  tag: string | null;
  /** The size target; null for full quality and custom. */
  bytes: number | null;
}

export const PRESET_ROWS: readonly PresetRowDef[] = [
  { id: 'full', name: 'Full quality', tag: null, bytes: null },
  { id: '10mb', name: '10 MB', tag: null, bytes: 10_000_000 },
  { id: '20mb', name: '20 MB', tag: 'Discord', bytes: 20_000_000 },
  { id: '50mb', name: '50 MB', tag: 'Nitro Basic', bytes: 50_000_000 },
  { id: '100mb', name: '100 MB', tag: null, bytes: 100_000_000 },
  { id: '1gb', name: '1 GB', tag: null, bytes: 1_000_000_000 },
  { id: 'custom', name: 'Custom', tag: null, bytes: null },
];

export const CUSTOM_MB_MIN = 1;
export const CUSTOM_MB_MAX = 10_000;
export const CUSTOM_MB_DEFAULT = 25;
/** The preset when nothing (or nothing valid) is stored: settings.json's default. */
export const DEFAULT_PRESET: PresetId = '20mb';

export interface PresetChoice {
  id: PresetId;
  /** Whole megabytes of the Custom row (kept while another row is selected). */
  customMb: number;
}

/** A whole number of megabytes in 1..=10000. */
export function clampCustomMb(mb: number): number {
  if (!Number.isFinite(mb)) return CUSTOM_MB_DEFAULT;
  return Math.min(CUSTOM_MB_MAX, Math.max(CUSTOM_MB_MIN, Math.round(mb)));
}

/** Reads `export.last_preset`: `full`, `10mb`, ..., `1gb` or `custom:<megabytes>`. */
export function parsePresetString(s: string | null | undefined): PresetChoice {
  const v = (s ?? '').trim().toLowerCase();
  const custom = /^custom:(\d+)$/.exec(v);
  if (custom) return { id: 'custom', customMb: clampCustomMb(Number(custom[1])) };
  const row = PRESET_ROWS.find((r) => r.id === v && r.id !== 'custom');
  return { id: row ? row.id : DEFAULT_PRESET, customMb: CUSTOM_MB_DEFAULT };
}

/** The stored form of a choice. */
export function presetString(c: PresetChoice): string {
  return c.id === 'custom' ? `custom:${clampCustomMb(c.customMb)}` : c.id;
}

/** Size target of a row in bytes; null for full quality. */
export function presetBytes(id: PresetId, customMb: number): number | null {
  if (id === 'custom') return clampCustomMb(customMb) * 1_000_000;
  return PRESET_ROWS.find((r) => r.id === id)?.bytes ?? null;
}

/** The backend's Preset for a row. */
export function presetFor(id: PresetId, customMb: number, keepTracks: boolean): ExportPreset {
  const bytes = presetBytes(id, customMb);
  return bytes === null ? { kind: 'full_quality', keep_tracks: keepTracks } : { kind: 'target_size', bytes };
}

/** What follows the clip name in the default file name: `20MB`, `1GB`, `25MB`, `export`. */
export function fileSuffix(id: PresetId, customMb: number): string {
  if (id === 'full') return 'export';
  if (id === '1gb') return '1GB';
  const bytes = presetBytes(id, customMb) ?? 0;
  return `${Math.round(bytes / 1_000_000)}MB`;
}

/** `<clip name> 20MB` and so on. */
export function defaultFileName(clipName: string, id: PresetId, customMb: number): string {
  return `${clipName} ${fileSuffix(id, customMb)}`;
}

/**
 * Video bitrate of a plan: `850 kbps` under 1 Mbps, one decimal under 100 Mbps (`2.4 Mbps`,
 * `12.6 Mbps`), none from 100 (`120 Mbps`).
 */
export function formatVideoBitrate(bps: number): string {
  if (!Number.isFinite(bps) || bps < 0) return '-';
  if (bps < 1_000_000) return `${Math.round(bps / 1000)} kbps`;
  const mbps = bps / 1_000_000;
  // 99.96 Mbps rounds to 100.0: show it without a decimal, like 100 and up.
  if (mbps < 99.95) return `${mbps.toFixed(1)} Mbps`;
  return `${Math.round(mbps)} Mbps`;
}

export interface PlanLine {
  text: string;
  /** The preset cannot work: the line is the planner's sentence in --warn and Export is off. */
  warn: boolean;
}

/** The second line of a preset row. `row` null: plans not known yet (an empty line). */
export function planLine(row: ExportPlanRow | null, id: PresetId, keepTracks: boolean): PlanLine {
  if (!row) return { text: '', warn: false };
  if (!row.ok) return { text: row.message, warn: true };
  const p = row.plan;
  if (id === 'full') {
    // Only a crop encodes the video at full quality.
    const video = p.video.copy ? 'Original video' : 'Cropped video';
    if (!keepTracks) return { text: `${video} · mixed audio`, warn: false };
    const n = p.audio.tracks;
    const tracks = n === 0 ? 'no audio' : n === 1 ? '1 track' : `${n} separate tracks`;
    return { text: `${video} · ${tracks}`, warn: false };
  }
  if (p.video.copy) return { text: 'Already fits · video copied', warn: false };
  return {
    text: `${p.video.height}p${Math.round(p.video.fps)} · ${formatVideoBitrate(p.video.bitrate_bps)}`,
    warn: false,
  };
}

/** What a tile says for a size that cannot work (in --warn). */
export const TOO_LONG = 'Too long';

/**
 * Line 2 of a size tile (ui-spec 7.1): the part of the plan before its first ` · ` (`720p30`,
 * `Fits already`), the whole plan when it has no separator, `Too long` (warn) for a size that
 * cannot work, empty while plans load.
 */
export function shortPlan(line: PlanLine): PlanLine {
  if (line.warn) return { text: TOO_LONG, warn: true };
  const cut = line.text.indexOf(' · ');
  return { text: cut < 0 ? line.text : line.text.slice(0, cut), warn: false };
}

export interface DetailLine {
  /** At the left: the whole plan, or the planner's sentence when `warn`. */
  text: string;
  warn: boolean;
  /** At the right: the size in bytes; null when nothing is shown (warn, loading, full). */
  bytes: number | null;
  /** The file is copied as it is: its real size, shown without `≈`. */
  exact: boolean;
}

/**
 * The detail line under the tiles for the selected size (ui-spec 7, 7.1). Empty for Full
 * quality (its size is on its tile) and while plans load.
 */
export function detailLine(row: ExportPlanRow | null, id: PresetId, keepTracks: boolean): DetailLine {
  if (!row || id === 'full') return { text: '', warn: false, bytes: null, exact: false };
  const line = planLine(row, id, keepTracks);
  if (line.warn || !row.ok) return { text: line.text, warn: true, bytes: null, exact: false };
  return { text: line.text, warn: false, bytes: row.plan.estimated_bytes, exact: row.plan.file_copy };
}

/** The running line's stage text (ui-spec 7.1). */
export function stageText(stage: ExportStage): string {
  switch (stage.kind) {
    case 'copying':
      return 'Copying';
    case 'mixing':
      return 'Mixing audio';
    case 'encoding':
      return stage.passes > 1 ? `Encoding, pass ${stage.pass} of ${stage.passes}` : 'Encoding';
    case 'retrying': {
      const over = stage.over_percent;
      const shown = over < 1 ? over.toFixed(1) : String(Math.round(over));
      return `${shown} % over target, re-encoding`;
    }
    case 'finishing':
      return 'Finishing';
  }
}

/** Stages are equal (the percentage never goes backwards within one). */
export function sameStage(a: ExportStage | null, b: ExportStage): boolean {
  return a !== null && JSON.stringify(a) === JSON.stringify(b);
}

/** Whole percent, `0 %` to `100 %`. */
export function percentText(fraction: number): string {
  const f = Number.isFinite(fraction) ? Math.min(1, Math.max(0, fraction)) : 0;
  return `${Math.floor(f * 100 + 1e-6)} %`;
}

export interface LaneMix {
  gain_db: number;
  muted: boolean;
  solo: boolean;
}

/**
 * Every lane with a file track as `{ index, gain_db, muted }`; `muted` is set for a muted lane
 * and for a lane silenced by another lane's solo (what is audible in the preview is exported).
 */
export function trackMixes(lanes: readonly LaneMix[], indices: readonly number[]): TrackMix[] {
  const anySolo = lanes.some((l) => l.solo);
  const out: TrackMix[] = [];
  lanes.forEach((l, i) => {
    const index = indices[i];
    if (index === undefined) return;
    out.push({ index, gain_db: l.gain_db, muted: l.muted || (anySolo && !l.solo) });
  });
  return out;
}

/** The last `n` lines of FFmpeg's output (blank trailing lines dropped). */
export function lastLines(text: string, n: number): string {
  const lines = text.replace(/\r\n?/g, '\n').split('\n');
  while (lines.length > 0 && lines[lines.length - 1]?.trim() === '') lines.pop();
  return lines.slice(-n).join('\n');
}

/** File name of a Windows or POSIX path. */
export function fileNameOf(path: string): string {
  return path.slice(Math.max(path.lastIndexOf('\\'), path.lastIndexOf('/')) + 1);
}

