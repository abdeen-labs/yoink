// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Timeline arithmetic: ruler ticks, the time under the pointer, snapping, the waveform drawing. No framework imports.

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

/**
 * The time under a pointer `x` px from the start of the time axis (negative or past its end in
 * the well's inset strips, or outside the well while a press is held), kept within the clip.
 */
export function timeAtX(x: number, start: number, pps: number, duration: number): number {
  const end = Math.max(0, duration);
  const t = pps > 0 && Number.isFinite(x) ? start + x / pps : start;
  return Math.max(0, Math.min(end, Number.isFinite(t) ? t : 0));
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
  /** Bars (or, without peaks, the dots). */
  colour: string;
  /** Bars that would pass full scale. */
  clip: string;
  /** Bar width, the space between bars, the least bar height, the space kept free above and
   *  below the tallest bar (CSS px, from tokens-editor.css). */
  bar: number;
  gap: number;
  min: number;
  pad: number;
}

/**
 * Draws the waveform as mirrored rounded bars (ui-spec 6.2) for the visible range, at device
 * pixel ratio. Each bar's height is the largest peak of the time its slot covers (bar and gap),
 * times `gain` (linear), never under `style.min`: silence is a row of dots and there is no centre
 * line. Bars that would pass full scale are drawn full height in `style.clip`. Bars sit on a grid
 * fixed in time, so scrolling does not make them shimmer. `peaks` null: dots only (loading, or an
 * empty track). Called only when an input changes, never per frame.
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
  g.setTransform(1, 0, 0, 1, 0, 0);
  g.clearRect(0, 0, w, h);
  g.setTransform(dpr, 0, 0, dpr, 0, 0);

  const pitch = style.bar + style.gap;
  if (!(pitch > 0) || !(view.pps > 0)) return;
  const mid = cssHeight / 2;
  const full = Math.max(style.min / 2, mid - style.pad);
  const radius = style.bar / 2;
  const offset = (((view.start * view.pps) % pitch) + pitch) % pitch;
  const values = peaks?.values ?? null;
  const per = peaks?.per_second ?? 0;
  const normal = new Path2D();
  let clipped: Path2D | null = null;

  for (let x = -offset; x < cssWidth; x += pitch) {
    let a = 0;
    if (values) {
      const t0 = view.start + x / view.pps;
      const i0 = Math.max(0, Math.floor(t0 * per));
      if (i0 >= values.length) break;
      const i1 = Math.max(i0 + 1, Math.ceil((t0 + pitch / view.pps) * per));
      let m = 0;
      for (let i = i0; i < i1 && i < values.length; i++) {
        const v = values[i] ?? 0;
        if (v > m) m = v;
      }
      a = (m / 32767) * gain;
    }
    const over = a > 1;
    const half = over ? full : Math.max(style.min / 2, a * full);
    const path = over ? (clipped ??= new Path2D()) : normal;
    path.roundRect(x, mid - half, style.bar, half * 2, radius);
  }
  g.fillStyle = style.colour;
  g.fill(normal);
  if (clipped) {
    g.fillStyle = style.clip;
    g.fill(clipped);
  }
}
