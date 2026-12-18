// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Timeline arithmetic: ruler ticks, snapping, the waveform drawing. No framework imports.

/** Major tick intervals (s), smallest first (ui-spec 6.2). */
const MAJORS = [0.1, 0.5, 1, 5, 10, 30, 60] as const;
/** Minor ticks per major interval. */
const MINOR_DIVISIONS: Record<number, number> = { 0.1: 2, 0.5: 5, 1: 5, 5: 5, 10: 5, 30: 6, 60: 6 };
/** Labels at least this far apart (px). */
export const LABEL_MIN_PX = 64;
/** Trim handles snap within this distance (px; Alt disables). */
export const SNAP_PX = 6;

export interface Tick {
  t: number;
  x: number;
  major: boolean;
  label: string;
}

function label(t: number, major: number): string {
  if (t >= 60 || major >= 60) {
    const tenths = Math.round(t * 10);
    const m = Math.floor(tenths / 600);
    const s = (tenths % 600) / 10;
    const ss = major < 1 ? s.toFixed(1).padStart(4, '0') : String(Math.round(s)).padStart(2, '0');
    return `${m}:${ss}`;
  }
  return major < 1 ? `${t.toFixed(1)}s` : `${Math.round(t)}s`;
}

/** Ticks for the visible range [start, start + width/pps]. */
export function rulerTicks(start: number, pps: number, width: number, duration: number): Tick[] {
  if (!(pps > 0) || width <= 0) return [];
  const major = MAJORS.find((m) => m * pps >= LABEL_MIN_PX) ?? 60 * Math.ceil(LABEL_MIN_PX / pps / 60);
  const minor = major / (MINOR_DIVISIONS[major] ?? 5);
  const end = Math.min(duration, start + width / pps);
  const ticks: Tick[] = [];
  const first = Math.ceil(start / minor - 1e-9);
  for (let i = first; i * minor <= end + 1e-9; i++) {
    const t = i * minor;
    const isMajor = Math.abs(t / major - Math.round(t / major)) < 1e-6;
    ticks.push({ t, x: (t - start) * pps, major: isMajor, label: isMajor ? label(t, major) : '' });
  }
  return ticks;
}

/** `t` moved to the nearest target within SNAP_PX, if any. */
export function snap(t: number, targets: number[], pps: number): number {
  let best = t;
  let bestPx = SNAP_PX + 1e-9;
  for (const target of targets) {
    const px = Math.abs(target - t) * pps;
    if (px <= bestPx) {
      best = target;
      bestPx = px;
    }
  }
  return best;
}

export interface WaveformStyle {
  colour: string;
  clip: string;
  line: string;
  opacity: number;
}

/**
 * Draws mirrored peak bars (one per device pixel column) for the visible range. `gain` is linear;
 * columns that would pass full scale are drawn full height in `clip`.
 */
export function drawWaveform(
  canvas: HTMLCanvasElement,
  cssWidth: number,
  cssHeight: number,
  peaks: { values: number[]; per_second: number } | null,
  view: { start: number; pps: number },
  gain: number,
  style: WaveformStyle,
): void {
  const dpr = window.devicePixelRatio || 1;
  const w = Math.max(1, Math.round(cssWidth * dpr));
  const h = Math.max(1, Math.round(cssHeight * dpr));
  if (canvas.width !== w) canvas.width = w;
  if (canvas.height !== h) canvas.height = h;
  const g = canvas.getContext('2d');
  if (!g) return;
  g.clearRect(0, 0, w, h);
  const mid = Math.floor(h / 2);
  g.fillStyle = style.line;
  g.globalAlpha = 1;
  g.fillRect(0, mid, w, Math.max(1, Math.round(dpr)));
  if (!peaks || peaks.values.length === 0) return;

  const half = h / 2;
  const secondsPerCol = 1 / (view.pps * dpr);
  const values = peaks.values;
  const per = peaks.per_second;
  g.globalAlpha = style.opacity;
  let clipped: number[] | null = null;
  g.fillStyle = style.colour;
  for (let x = 0; x < w; x++) {
    const t0 = view.start + x * secondsPerCol;
    const i0 = Math.floor(t0 * per);
    const i1 = Math.max(i0 + 1, Math.floor((t0 + secondsPerCol) * per));
    if (i0 >= values.length) break;
    let m = 0;
    for (let i = Math.max(0, i0); i < i1 && i < values.length; i++) {
      const v = values[i] ?? 0;
      if (v > m) m = v;
    }
    if (m <= 0) continue;
    const a = (m / 32767) * gain;
    if (a > 1) {
      (clipped ??= []).push(x);
      continue;
    }
    const bar = Math.max(1, Math.round(a * half));
    g.fillRect(x, mid - bar, 1, bar * 2);
  }
  if (clipped) {
    g.fillStyle = style.clip;
    for (const x of clipped) g.fillRect(x, 0, 1, h);
  }
  g.globalAlpha = 1;
}
