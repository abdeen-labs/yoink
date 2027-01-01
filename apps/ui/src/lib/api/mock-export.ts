// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// The export half of the mock backend: a small model of yoink-export's planner (enough for an
// encoded row, a "fits already" row and a too-long row) and a simulated job with progress
// events. Part of the mock chunk.
//
// The outcome of the next run: `?export=normal|retry|fail|clipboard|collide` in the URL, or at
// any time from the dev console `window.__yoinkMock.exportOutcome = 'fail'`.
//   normal     Mixing audio, Encoding pass 1 of 2, pass 2 of 2, Finishing (about 4 s) for an
//              encoded preset; Copying or Mixing audio, then Finishing, for one that is copied
//   retry      the same with "3 % over target, encoding again" after pass 2
//   fail       FFmpeg fails during pass 1, with output for Details
//   clipboard  done, but the copy to the clipboard fails
//   collide    a file with the name exists already: Done shows `name (2).mp4`
// A batch (several clips from the library) runs each clip in about 1.5 s; `fail` makes its second
// clip fail and `clipboard` its copy to the clipboard.
// `window.__yoinkMock.pickFolder` is the folder `Change…` returns (null: the dialog is canceled).
// Every exported path is kept in `window.__yoinkMock.exports`.

import { BackendError } from './backend';
import type {
  ErrorCode,
  BatchFinished,
  BatchProgress,
  BatchResult,
  BatchStartArgs,
  BatchStarted,
  ClipOpen,
  Crop,
  ExportDefaults,
  ExportFinished,
  ExportPlan,
  ExportPlanRow,
  ExportPlansArgs,
  ExportPreset,
  ExportProgress,
  ExportStage,
  ExportStartArgs,
  ExportStarted,
  Settings,
  TrackMix,
  Trim,
} from './types';

export const exportOutcomes = ['normal', 'retry', 'fail', 'clipboard', 'collide'] as const;
export type ExportOutcome = (typeof exportOutcomes)[number];

/** Tick of the simulated job and the length of each stage and of finishing (ms). */
const TICK_MS = 100;
const STAGE_MS = 1000;
const FINISH_MS = 400;
const LATENCY_MS = 30;
/** yoink-export's planner constants (architecture 15), simplified. */
const MARGIN = 0.97;
const MIN_VIDEO_BPS = 150_000;
const FIT_OVERHEAD = 65_536;
const LADDER = [1440, 1080, 720, 540, 480, 360];

interface MockExportState {
  exportOutcome: string;
  pickFolder: string | null;
  exports: string[];
}

const delay = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** What the mock planner needs of a clip. */
interface Source {
  bytes: number;
  duration: number;
  width: number;
  height: number;
  fps: number;
  /** Audio tracks with samples. */
  present: number[];
}

function sourceOf(open: ClipOpen): Source {
  return {
    bytes: open.clip.bytes,
    duration: open.duration_s,
    width: open.width,
    height: open.height,
    fps: open.fps,
    present: open.tracks.filter((t) => !t.empty).map((t) => t.index),
  };
}

function audible(tracks: TrackMix[], present: number[]): TrackMix[] {
  return tracks.filter((t) => !t.muted && t.gain_db > -60 && present.includes(t.index));
}

/** The planner, simplified: the same rules for fitting, the ladder and "too long". */
export function mockPlan(whole: Source, trim: Trim | null, crop: Crop | null, tracks: TrackMix[], preset: ExportPreset): ExportPlanRow {
  // A cropped picture is always encoded, and weighs less.
  const weight = crop ? Math.sqrt((crop.width * crop.height) / (whole.width * whole.height)) : 1;
  const src: Source = crop ? { ...whole, width: crop.width, height: crop.height, bytes: whole.bytes * weight } : whole;
  const inS = trim?.in_s ?? 0;
  const outS = trim?.out_s ?? src.duration;
  const range = Math.max(0.001, outS - inS);
  const trimmed = trim !== null;
  const audio = audible(tracks, src.present);
  const srcVideoBps = (src.bytes * 8) / Math.max(0.001, src.duration);
  const video = (copy: boolean, w: number, h: number, fps: number, bps: number): ExportPlan['video'] => ({
    copy,
    width: w,
    height: h,
    fps,
    bitrate_bps: Math.round(bps),
    encoder: copy ? 'copy' : 'libx264',
    two_pass: !copy,
  });
  if (preset.kind === 'full_quality') {
    const unchanged = tracks.length === src.present.length && tracks.every((t) => !t.muted && t.gain_db === 0);
    const fileCopy = preset.keep_tracks && !trimmed && !crop && unchanged;
    const n = preset.keep_tracks ? audio.length : Math.min(1, audio.length);
    return {
      ok: true,
      plan: {
        file_copy: fileCopy,
        video: video(!crop, src.width, src.height, src.fps, srcVideoBps),
        audio: { copy: fileCopy, mix_to_one: !preset.keep_tracks, bitrate_bps: fileCopy ? 0 : 192_000, tracks: n },
        in_s: inS,
        out_s: outS,
        duration_s: range,
        estimated_bytes: fileCopy ? src.bytes : Math.round((src.bytes * range) / src.duration),
      },
    };
  }
  const target = preset.bytes;
  const budget = (target * 8 * MARGIN) / range;
  let audioBps = audio.length > 0 ? 128_000 : 0;
  if (audioBps && budget - audioBps < 1_500_000) audioBps = 96_000;
  if (audioBps && budget - audioBps < 400_000) audioBps = 64_000;
  const videoBps = budget - audioBps;
  if (videoBps < MIN_VIDEO_BPS) {
    const max = Math.floor(((target * 8 * MARGIN) / (MIN_VIDEO_BPS + audioBps)) * 10) / 10;
    return { ok: false, code: 'too_long', message: `Too long for this size. Trim the clip to ${max.toFixed(1)} s or less.` };
  }
  const audioOut = { copy: false, mix_to_one: true, bitrate_bps: audioBps, tracks: audio.length > 0 ? 1 : 0 };
  // A trimmed copy starts at the keyframe before the in point: about 10 % more.
  const videoBytes = trimmed ? ((src.bytes * range) / src.duration) * 1.1 : src.bytes;
  const fits = videoBytes + (audioBps * range) / 8 + FIT_OVERHEAD <= target;
  const row = (v: ExportPlan['video'], bytes: number): ExportPlanRow => ({
    ok: true,
    plan: { file_copy: false, video: v, audio: audioOut, in_s: inS, out_s: outS, duration_s: range, estimated_bytes: Math.round(bytes) },
  });
  if (!crop && (fits || videoBps >= srcVideoBps)) {
    return row(video(true, src.width, src.height, src.fps, srcVideoBps), videoBytes + (audioBps * range) / 8);
  }
  let fps = src.fps;
  const bpp = (h: number, f: number) => videoBps / (((h * src.width) / src.height) * h * f);
  if (fps >= 50 && bpp(src.height, fps) < 0.06) fps = Math.max(30, fps / 2);
  const heights = [src.height, ...LADDER.filter((h) => h < src.height)];
  const height = heights.find((h) => bpp(h, fps) >= 0.04) ?? 360;
  const width = Math.round((height * src.width) / src.height / 2) * 2;
  return row(video(false, width, height, fps, videoBps), ((videoBps + audioBps) * range) / 8);
}

export interface MockExport {
  defaults(): Promise<ExportDefaults>;
  plans(args: ExportPlansArgs): Promise<ExportPlanRow[]>;
  pickFolder(): Promise<string | null>;
  start(args: ExportStartArgs): Promise<ExportStarted>;
  startBatch(args: BatchStartArgs): Promise<BatchStarted>;
  cancel(job: number): Promise<void>;
}

interface Running {
  job: number;
  timer: ReturnType<typeof setInterval> | null;
  /** Ends the job as canceled (the timer is already stopped). */
  canceled: () => void;
}

/** Length of one clip of a batch (ms). */
const BATCH_CLIP_MS = 1500;
/** Where the backend puts copies made for sharing. */
const SHARED_DIR = 'C:\\Users\\you\\AppData\\Local\\Yoink\\cache\\shared';

export function createMockExport(opts: {
  outcome: ExportOutcome;
  settings: () => Settings;
  clipsDir: string;
  open: (path: string) => Promise<ClipOpen>;
  progress: (p: ExportProgress) => void;
  finished: (f: ExportFinished) => void;
  batchProgress: (p: BatchProgress) => void;
  batchFinished: (f: BatchFinished) => void;
}): MockExport {
  const state: MockExportState = {
    exportOutcome: opts.outcome,
    pickFolder: 'D:\\Shared\\Clips for Discord',
    exports: [],
  };
  // The switches live on the object the editor mock made (it is created first).
  const mock = Object.assign(window.__yoinkMock ?? { editSaves: [] }, state);
  window.__yoinkMock = mock;
  const allowed = new Set<string>();
  const existing = new Set<string>();
  let nextJob = 1;
  let running: Running | null = null;

  function settingsDir(): string {
    const d = opts.settings().export.dir;
    return d && d.trim() ? d : `${opts.clipsDir}\\Exports`;
  }

  function sanitize(stem: string): string {
    const s = stem
      .replace(/[<>:"/\\|?*\u0000-\u001f]/g, ' ')
      .replace(/\s+/g, ' ')
      .trim()
      .replace(/[. ]+$/, '');
    if (!s) throw new BackendError('invalid_name', 'Enter a name.');
    return s.slice(0, 80);
  }

  function checkDir(arg: string | null): string {
    const dir = arg ?? settingsDir();
    const dirKey = dir.toLowerCase();
    if (arg !== null && dirKey !== settingsDir().toLowerCase() && !allowed.has(dirKey)) {
      throw new BackendError('dir_not_allowed', `${arg} is not an export folder. Choose it with Change… first.`);
    }
    return dir;
  }

  /** The first free `<stem>.mp4`, `<stem> (2).mp4`, ... in `dir`. */
  function freeName(dir: string, stem: string): string {
    let n = 1;
    const name = () => `${dir}\\${n === 1 ? stem : `${stem} (${n})`}.mp4`;
    while (existing.has(name().toLowerCase())) n++;
    return name();
  }

  function outcome(): ExportOutcome {
    const v = mock.exportOutcome;
    return (exportOutcomes as readonly string[]).includes(v) ? (v as ExportOutcome) : 'normal';
  }

  return {
    async defaults() {
      await delay(LATENCY_MS);
      const s = opts.settings().export;
      return { dir: settingsDir(), copy_to_clipboard: s.copy_to_clipboard, last_preset: s.last_preset, share_preset: s.share_preset };
    },

    async plans(args) {
      const open = await opts.open(args.input);
      if (!open.ffmpeg) {
        throw new BackendError('ffmpeg_not_found', 'FFmpeg was not found. Set its location in Settings or put ffmpeg.exe on PATH.');
      }
      await delay(LATENCY_MS);
      const src = sourceOf(open);
      return args.presets.map((p) => mockPlan(src, args.trim, args.crop, args.tracks, p));
    },

    async pickFolder() {
      await delay(300);
      const dir = mock.pickFolder ?? null;
      if (dir) allowed.add(dir.toLowerCase());
      return dir;
    },

    async start(args) {
      await delay(LATENCY_MS);
      if (running) throw new BackendError('busy', 'An export is already running.');
      const dir = checkDir(args.dir);
      const open = await opts.open(args.input);
      const plan = mockPlan(sourceOf(open), args.trim, args.crop, args.tracks, args.preset);
      if (!plan.ok) throw new BackendError(plan.code, plan.message);
      const stem = sanitize(args.file_stem);
      const how = outcome();
      if (how === 'collide') existing.add(`${dir}\\${stem}.mp4`.toLowerCase());
      const output = freeName(dir, stem);
      const job = nextJob++;
      const encoded = !plan.plan.video.copy || how === 'retry' || how === 'fail';
      const stages: ExportStage[] = [];
      if (plan.plan.file_copy) stages.push({ kind: 'copying' });
      else stages.push({ kind: 'mixing' });
      if (encoded) {
        stages.push({ kind: 'encoding', pass: 1, passes: 2 }, { kind: 'encoding', pass: 2, passes: 2 });
        if (how === 'retry') {
          stages.push({ kind: 'retrying', attempt: 1, over_percent: 3.2 });
          stages.push({ kind: 'encoding', pass: 1, passes: 2 }, { kind: 'encoding', pass: 2, passes: 2 });
        }
      }
      stages.push({ kind: 'finishing' });
      // Whole-job fractions per stage, like the runner (two passes share 0.35 / 0.65).
      const span = (s: ExportStage): [number, number] => {
        if (s.kind === 'encoding' && s.passes === 2) return s.pass === 1 ? [0, 0.35] : [0.35, 1];
        if (s.kind === 'finishing') return [1, 1];
        if (s.kind === 'retrying') return [0, 0];
        return [0, 1];
      };
      let index = 0;
      let elapsed = 0;
      const finish = (f: ExportFinished) => {
        if (!running || running.job !== job) return;
        if (running.timer !== null) clearInterval(running.timer);
        running = null;
        opts.finished(f);
      };
      running = {
        job,
        timer: null,
        canceled: () =>
          setTimeout(() => finish({ job, ok: false, code: 'canceled', message: 'Export canceled.', details: null }), 60),
      };
      const tick = () => {
        const stage = stages[index];
        if (!stage) return;
        const [lo, hi] = span(stage);
        const f = Math.min(1, elapsed / STAGE_MS);
        opts.progress({ job, stage, fraction: lo + (hi - lo) * f });
        if (how === 'fail' && stage.kind === 'encoding' && stage.pass === 1 && f >= 0.4) {
          const lines = Array.from(
            { length: 20 },
            (_, i) => `frame=${(i + 1) * 30} fps=58 q=28.0 size=${(i + 1) * 512}KiB time=00:00:0${i % 10}.50 bitrate=2412.3kbits/s`,
          );
          lines.push('[libx264 @ 000001c4a2b3c400] Error while encoding frame 612: Cannot allocate memory');
          lines.push('Conversion failed!');
          finish({ job, ok: false, code: 'ffmpeg_failed', message: 'FFmpeg failed with exit code 1.', details: lines.join('\n') });
          return;
        }
        elapsed += TICK_MS;
        if (elapsed <= (stage.kind === 'finishing' ? FINISH_MS : STAGE_MS)) return;
        elapsed = 0;
        index++;
        if (index < stages.length) return;
        existing.add(output.toLowerCase());
        mock.exports.push(output);
        const clipboardFails = how === 'clipboard';
        finish({
          job,
          ok: true,
          output,
          bytes: Math.round(plan.plan.estimated_bytes * 0.98),
          attempts: how === 'retry' ? 2 : 1,
          copied: args.copy_to_clipboard && !clipboardFails,
          copy_error: args.copy_to_clipboard && clipboardFails ? 'The clipboard is in use by another program.' : null,
        });
      };
      running.timer = setInterval(tick, TICK_MS);
      // The first report can arrive before export_start answers, as in the app.
      tick();
      return { job, output };
    },

    async startBatch(args) {
      await delay(LATENCY_MS);
      if (running) throw new BackendError('busy', 'An export is already running.');
      if (args.items.length === 0) throw new BackendError('invalid_path', 'No clips to export.');
      const dir = args.share ? SHARED_DIR : checkDir(args.dir);
      const how = outcome();
      const job = nextJob++;
      const items = args.items.length;
      const results: BatchResult[] = [];
      let item = 0;
      let elapsed = 0;
      let current: { output: string; bytes: number } | BatchResult | null = null;
      const end = (canceled: boolean) => {
        if (!running || running.job !== job) return;
        if (running.timer !== null) clearInterval(running.timer);
        running = null;
        const outputs = results.filter((r) => r.ok);
        const copy = (args.copy_to_clipboard || args.share === true) && !canceled && outputs.length > 0;
        const clipboardFails = how === 'clipboard';
        opts.batchFinished({
          job,
          canceled,
          results: [...results],
          copied: copy && !clipboardFails,
          copy_error: copy && clipboardFails ? 'The clipboard is in use by another program.' : null,
        });
      };
      /** Checks the next clip: a plan that cannot work fails at once, like the job. */
      const prepare = async (i: number) => {
        const it = args.items[i];
        if (!it) return null;
        let open: ClipOpen;
        try {
          open = await opts.open(it.input);
        } catch (e) {
          const err = BackendError.from(e);
          return { item: i, ok: false as const, code: err.code, message: err.message, details: null };
        }
        const plan = mockPlan(sourceOf(open), it.trim, it.crop, it.tracks, args.preset);
        if (!plan.ok) return { item: i, ok: false as const, code: plan.code, message: plan.message, details: null };
        if (how === 'fail' && i === 1) {
          return { item: i, ok: false as const, code: 'ffmpeg_failed' as ErrorCode, message: 'FFmpeg failed with exit code 1.', details: 'Conversion failed!' };
        }
        let stem: string;
        try {
          stem = sanitize(it.file_stem);
        } catch (e) {
          const err = BackendError.from(e);
          return { item: i, ok: false as const, code: err.code, message: err.message, details: null };
        }
        const output = freeName(dir, stem);
        existing.add(output.toLowerCase());
        return { output, bytes: Math.round(plan.plan.estimated_bytes * 0.98) };
      };
      let preparing = false;
      const tick = () => {
        if (preparing || !running || running.job !== job) return;
        if (current === null) {
          preparing = true;
          void prepare(item).then((c) => {
            preparing = false;
            current = c;
            elapsed = 0;
          });
          return;
        }
        if ('ok' in current) {
          results.push(current);
        } else {
          const f = Math.min(1, elapsed / BATCH_CLIP_MS);
          const stage: ExportStage =
            f < 0.15 ? { kind: 'mixing' } : f < 0.5 ? { kind: 'encoding', pass: 1, passes: 2 } : f < 0.95 ? { kind: 'encoding', pass: 2, passes: 2 } : { kind: 'finishing' };
          opts.batchProgress({ job, item, items, stage, fraction: f });
          elapsed += TICK_MS;
          if (f < 1) return;
          mock.exports.push(current.output);
          results.push({ item, ok: true, output: current.output, bytes: current.bytes });
        }
        current = null;
        item++;
        if (item >= items) end(false);
      };
      running = { job, timer: setInterval(tick, TICK_MS), canceled: () => setTimeout(() => end(true), 60) };
      return { job, items };
    },

    async cancel(job) {
      await delay(LATENCY_MS);
      const r = running;
      if (!r || r.job !== job) return;
      if (r.timer !== null) clearInterval(r.timer);
      r.timer = null;
      r.canceled();
    },
  };
}
