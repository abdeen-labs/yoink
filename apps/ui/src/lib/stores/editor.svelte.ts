// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The clip editor (ui-spec 6): the open clip, its edits with undo and redo, the timeline view
// (zoom and scroll), the focused lane, loop, and what has loaded. Edits are saved 400 ms after
// the last change and when the editor is left, the window is hidden or the page unloads.
// Nothing here changes at playback rate: the playhead, timecode and meters never pass through
// this store.

import {
  backend,
  BackendError,
  type ClipOpen,
  type EditState,
  type EditorTrack,
  type FilmstripInfo,
  type PeaksDto,
  type TrackRole,
} from '../api';

/** InlineStatus's message (tsc cannot read types exported from .svelte files). */
export interface StatusMessage {
  text: string;
  tone: 'ok' | 'warn' | 'err';
  transient?: boolean;
}

/** Autosave delay after the last change (ms; behavior, not style). */
const SAVE_DELAY_MS = 400;
/** Undo history length. */
const HISTORY_MAX = 200;
/** Shortest selection (s). */
export const MIN_SELECTION_S = 0.5;
export const GAIN_MIN_DB = -60;
export const GAIN_MAX_DB = 12;

const SAVED_ROLES: readonly TrackRole[] = ['game', 'comms', 'mic'];
const FFMPEG_MISSING = new Set(['ffmpeg_not_found', 'ffmpeg_unusable']);

export interface LaneEdit {
  gain_db: number;
  muted: boolean;
  solo: boolean;
}

/** The editable state, by lane (audio track position). Undo works on this. */
export interface EditModel {
  trim: { in_s: number; out_s: number } | null;
  lanes: LaneEdit[];
}

export type Load<T> = { state: 'loading' } | { state: 'ready'; value: T } | { state: 'error'; message: string } | { state: 'none' };

const neutralLane = (): LaneEdit => ({ gain_db: 0, muted: false, solo: false });

function sameModel(a: EditModel, b: EditModel): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

function clone(m: EditModel): EditModel {
  return { trim: m.trim ? { ...m.trim } : null, lanes: m.lanes.map((l) => ({ ...l })) };
}

/** Reads a stored edit state onto the clip's tracks (roles match lanes; others start neutral). */
function modelFrom(tracks: EditorTrack[], state: EditState, duration: number): EditModel {
  const used = new Set<TrackRole>();
  const lanes = tracks.map((t) => {
    if (t.role === 'other' || used.has(t.role)) return neutralLane();
    used.add(t.role);
    const e = state.tracks.find((x) => x.role === t.role);
    return e ? { gain_db: e.gain_db, muted: e.muted, solo: e.solo } : neutralLane();
  });
  return { trim: normalizeTrim(state.trim, duration), lanes };
}

function normalizeTrim(trim: { in_s: number; out_s: number } | null, duration: number) {
  if (!trim) return null;
  const inS = Math.max(0, Math.min(trim.in_s, duration));
  const outS = Math.max(inS, Math.min(trim.out_s, duration));
  if (outS - inS < MIN_SELECTION_S) return null;
  if (inS <= 1e-3 && outS >= duration - 1e-3) return null;
  return { in_s: inS, out_s: outS };
}

/** Effective per-lane audibility: mute, solo (additive) and the silent bottom of the slider. */
export function audibleLanes(lanes: LaneEdit[]): boolean[] {
  const anySolo = lanes.some((l) => l.solo);
  return lanes.map((l) => !l.muted && (!anySolo || l.solo) && l.gain_db > GAIN_MIN_DB);
}

class Editor {
  /** The clip shown (also while it loads). */
  path: string | null = $state(null);
  open: ClipOpen | null = $state.raw(null);
  /** Opening failed: the message, and whether it was a missing development media folder. */
  error: { message: string; code: string } | null = $state(null);
  model: EditModel = $state.raw({ trim: null, lanes: [] });
  canUndo = $state(false);
  canRedo = $state(false);
  /** Lane (track position) the keyboard acts on. */
  focusLane = $state(0);
  loop = $state(false);
  playing = $state(false);
  /** Ctrl+E: the export panel is open. */
  exportOpen = $state(false);
  /** An export runs: trim, gains, mute, solo, undo and redo are locked (ui-spec 7). */
  exportLocked = $state(false);
  /** Timeline: first visible second and pixels per second (null: the whole clip fits). */
  viewStart = $state(0);
  pps: number | null = $state(null);
  /** Width of the lane bodies, px. */
  bodyWidth = $state(0);
  /** Audio URLs and peaks by lane; the filmstrip. */
  audio: Load<string | null>[] = $state([]);
  peaks: Load<PeaksDto>[] = $state([]);
  strip: Load<FilmstripInfo> = $state({ state: 'none' });
  /** FFmpeg cannot be used (clip_open says so, or a product failed for that reason). */
  ffmpegMissing = $state(false);
  /** The Web Audio fallback is on. */
  fallback = $state(false);
  /** The video or an audio file could not be played. */
  mediaError: string | null = $state(null);
  /** The header's transient message. */
  status: StatusMessage | null = $state(null);

  private undoStack: EditModel[] = [];
  private redoStack: EditModel[] = [];
  private gestureStart: EditModel | null = null;
  private saveTimer: ReturnType<typeof setTimeout> | null = null;
  private dirty = false;
  private saving: Promise<void> = Promise.resolve();
  private generation = 0;

  constructor() {
    if (typeof window !== 'undefined') {
      document.addEventListener('visibilitychange', () => {
        if (document.visibilityState === 'hidden') void this.flush();
      });
      window.addEventListener('beforeunload', () => void this.flush());
    }
  }

  get duration(): number {
    return this.open?.duration_s ?? 0;
  }

  get fps(): number {
    return this.open?.fps && this.open.fps > 0 ? this.open.fps : 60;
  }

  /** The selection; the whole clip without a trim. */
  get range(): { in_s: number; out_s: number } {
    return this.model.trim ?? { in_s: 0, out_s: this.duration };
  }

  get audible(): boolean[] {
    return audibleLanes(this.model.lanes);
  }

  /** Effective pixels per second. */
  get scale(): number {
    const fit = this.duration > 0 && this.bodyWidth > 0 ? this.bodyWidth / this.duration : 1;
    return this.pps ?? fit;
  }

  get fitScale(): number {
    return this.duration > 0 && this.bodyWidth > 0 ? this.bodyWidth / this.duration : 1;
  }

  // -------------------------------------------------------------------------------------------
  // Opening and leaving

  /** Opens a clip (the current one is saved first). */
  async load(path: string): Promise<void> {
    if (this.path === path && (this.open || !this.error)) return;
    await this.close();
    const gen = ++this.generation;
    this.path = path;
    this.open = null;
    this.error = null;
    this.mediaError = null;
    this.fallback = false;
    this.exportOpen = false;
    this.playing = false;
    this.viewStart = 0;
    this.pps = null;
    this.focusLane = 0;
    this.undoStack = [];
    this.redoStack = [];
    this.gestureStart = null;
    this.syncHistory();
    let open: ClipOpen;
    try {
      open = await backend.clipOpen(path);
    } catch (e) {
      if (gen !== this.generation) return;
      const err = BackendError.from(e);
      this.error = { message: err.message, code: err.code };
      backend.uiLog('error', `clip_open failed: ${err.code}: ${err.message}`);
      return;
    }
    if (gen !== this.generation) return;
    this.open = open;
    this.ffmpegMissing = !open.ffmpeg;
    this.model = modelFrom(open.tracks, open.edit, open.duration_s);
    this.audio = open.tracks.map((t) => (t.empty ? { state: 'ready', value: null } : { state: 'loading' }));
    this.peaks = open.tracks.map((t) =>
      t.empty ? { state: 'ready', value: { per_second: 100, values: [] } } : { state: 'loading' },
    );
    this.strip = open.clip.strip ? { state: 'ready', value: open.clip.strip } : { state: 'loading' };
    backend.uiLog(
      'info',
      `clip_open ${open.clip.file_name}: ${open.duration_s.toFixed(3)} s, ${open.width}x${open.height} @ ${open.fps}, ` +
        `${open.video_codec}, tracks [${open.tracks.map((t) => `${t.index}:${t.role}${t.empty ? '(empty)' : ''}`).join(', ')}], ` +
        `ffmpeg ${open.ffmpeg}, trim ${open.edit.trim ? `${open.edit.trim.in_s}-${open.edit.trim.out_s}` : 'none'}`,
    );
    this.fetchProducts(open, gen);
  }

  private fetchProducts(open: ClipOpen, gen: number): void {
    const path = open.clip.path;
    const failed = (e: unknown): string => {
      const err = BackendError.from(e);
      if (FFMPEG_MISSING.has(err.code)) this.ffmpegMissing = true;
      return err.message;
    };
    if (!open.ffmpeg) {
      this.audio = open.tracks.map(() => ({ state: 'ready', value: null }));
      this.peaks = open.tracks.map((t) =>
        t.empty ? { state: 'ready', value: { per_second: 100, values: [] } } : { state: 'none' },
      );
      this.strip = { state: 'none' };
      return;
    }
    // Dispatch all preview-audio extractions first so playback-critical `.m4a` tracks acquire
    // FFmpeg permits ahead of waveform peaks and filmstrips.
    open.tracks.forEach((t, i) => {
      if (t.empty) return;
      backend.clipAudio(path, t.index).then(
        (file) => {
          if (gen === this.generation) this.audio[i] = { state: 'ready', value: file };
        },
        (e: unknown) => {
          if (gen === this.generation) this.audio[i] = { state: 'error', message: failed(e) };
        },
      );
    });
    open.tracks.forEach((t, i) => {
      if (t.empty) return;
      backend.clipPeaks(path, t.index).then(
        (p) => {
          if (gen === this.generation) this.peaks[i] = { state: 'ready', value: p };
        },
        (e: unknown) => {
          if (gen === this.generation) this.peaks[i] = { state: 'error', message: failed(e) };
        },
      );
    });
    if (!open.clip.strip) {
      backend.libraryFilmstrip(path).then(
        (s) => {
          if (gen === this.generation) this.strip = { state: 'ready', value: s };
        },
        (e: unknown) => {
          if (gen === this.generation) this.strip = { state: 'error', message: failed(e) };
        },
      );
    }
  }

  /** Leaves the clip: pending edits are saved. */
  async close(): Promise<void> {
    await this.flush();
    this.generation++;
    this.path = null;
    this.open = null;
    this.error = null;
    this.exportOpen = false;
    this.playing = false;
  }

  /** The clip was renamed: same clip, new path. */
  renamed(open: ClipOpen['clip']): void {
    if (!this.open) return;
    this.open = { ...this.open, clip: open };
    this.path = open.path;
  }

  // -------------------------------------------------------------------------------------------
  // Edits and history

  /** Starts a gesture (a drag): the edits until `end` are one undo step. */
  begin(): void {
    if (this.exportLocked) return;
    this.gestureStart ??= clone(this.model);
  }

  /** Ends the gesture started by `begin`. */
  end(): void {
    const start = this.gestureStart;
    this.gestureStart = null;
    if (!start || sameModel(start, this.model)) return;
    this.undoStack.push(start);
    if (this.undoStack.length > HISTORY_MAX) this.undoStack.shift();
    this.redoStack = [];
    this.syncHistory();
  }

  /** Changes the model; inside a gesture, or as a gesture of its own. */
  change(fn: (m: EditModel) => void): void {
    if (this.exportLocked) return;
    const own = this.gestureStart === null;
    if (own) this.begin();
    const next = clone(this.model);
    fn(next);
    next.trim = normalizeTrim(next.trim, this.duration);
    if (!sameModel(next, this.model)) {
      this.model = next;
      this.scheduleSave();
    }
    if (own) this.end();
  }

  undo(): void {
    if (this.exportLocked) return;
    this.end();
    const prev = this.undoStack.pop();
    if (!prev) return;
    this.redoStack.push(clone(this.model));
    this.model = prev;
    this.syncHistory();
    this.scheduleSave();
  }

  redo(): void {
    if (this.exportLocked) return;
    this.end();
    const next = this.redoStack.pop();
    if (!next) return;
    this.undoStack.push(clone(this.model));
    this.model = next;
    this.syncHistory();
    this.scheduleSave();
  }

  private syncHistory(): void {
    this.canUndo = this.undoStack.length > 0;
    this.canRedo = this.redoStack.length > 0;
  }

  setGain(lane: number, db: number): void {
    const v = Math.max(GAIN_MIN_DB, Math.min(GAIN_MAX_DB, Math.round(db * 10) / 10));
    this.change((m) => {
      const l = m.lanes[lane];
      if (l) l.gain_db = v;
    });
  }

  toggleMute(lane: number): void {
    this.change((m) => {
      const l = m.lanes[lane];
      if (l) l.muted = !l.muted;
    });
  }

  toggleSolo(lane: number): void {
    this.change((m) => {
      const l = m.lanes[lane];
      if (l) l.solo = !l.solo;
    });
  }

  /** Sets the in point (keeping at least the minimum selection before the out point). */
  setIn(t: number): void {
    this.change((m) => {
      const out = m.trim?.out_s ?? this.duration;
      const inS = Math.max(0, Math.min(t, out - MIN_SELECTION_S));
      m.trim = { in_s: inS, out_s: out };
      if (out - inS < MIN_SELECTION_S) m.trim = { in_s: inS, out_s: Math.min(this.duration, inS + MIN_SELECTION_S) };
    });
  }

  setOut(t: number): void {
    this.change((m) => {
      const inS = m.trim?.in_s ?? 0;
      const out = Math.min(this.duration, Math.max(t, inS + MIN_SELECTION_S));
      m.trim = { in_s: Math.min(inS, Math.max(0, out - MIN_SELECTION_S)), out_s: out };
    });
  }

  /** Moves the whole selection to start at `inS`, keeping its length. */
  moveSelection(inS: number): void {
    this.change((m) => {
      if (!m.trim) return;
      const len = m.trim.out_s - m.trim.in_s;
      const start = Math.max(0, Math.min(this.duration - len, inS));
      m.trim = { in_s: start, out_s: start + len };
    });
  }

  clearTrim(): void {
    this.change((m) => {
      m.trim = null;
    });
  }

  // -------------------------------------------------------------------------------------------
  // Saving

  private scheduleSave(): void {
    this.dirty = true;
    if (this.saveTimer !== null) clearTimeout(this.saveTimer);
    this.saveTimer = setTimeout(() => {
      this.saveTimer = null;
      void this.flush();
    }, SAVE_DELAY_MS);
  }

  /** Saves pending edits now. */
  flush(): Promise<void> {
    if (this.saveTimer !== null) {
      clearTimeout(this.saveTimer);
      this.saveTimer = null;
    }
    const open = this.open;
    if (!this.dirty || !open) return this.saving;
    this.dirty = false;
    const state = this.toState(open);
    this.saving = this.saving.then(() =>
      backend.editSave(open.clip.clip_id, state).then(
        () => {},
        (e: unknown) => {
          const err = BackendError.from(e);
          this.status = { text: `Edits not saved: ${err.message}`, tone: 'err' };
          backend.uiLog('error', `edit_save failed: ${err.code}: ${err.message}`);
        },
      ),
    );
    return this.saving;
  }

  private toState(open: ClipOpen): EditState {
    const m = this.model;
    const tracks = SAVED_ROLES.map((role) => {
      const i = open.tracks.findIndex((t) => t.role === role);
      const l = (i >= 0 ? m.lanes[i] : undefined) ?? neutralLane();
      return { role, gain_db: l.gain_db, muted: l.muted, solo: l.solo };
    });
    return { version: open.edit.version || 1, clip_id: open.clip.clip_id, trim: m.trim ? { ...m.trim } : null, tracks };
  }

  // -------------------------------------------------------------------------------------------
  // Timeline view

  /** Largest zoom: 8 px per frame. */
  get maxScale(): number {
    return 8 * this.fps;
  }

  /** Visible seconds. */
  get visibleSeconds(): number {
    return this.bodyWidth / this.scale;
  }

  /** Sets zoom (px/s) keeping time `anchorT` under pixel `anchorX`. */
  zoomTo(pps: number, anchorT: number, anchorX: number): void {
    const fit = this.fitScale;
    const next = Math.max(fit, Math.min(this.maxScale, pps));
    if (next <= fit * 1.0001) {
      this.pps = null;
      this.viewStart = 0;
      return;
    }
    this.pps = next;
    this.scrollTo(anchorT - anchorX / next);
  }

  scrollTo(start: number): void {
    const max = Math.max(0, this.duration - this.bodyWidth / this.scale);
    this.viewStart = Math.max(0, Math.min(max, start));
  }

  fitClip(): void {
    this.pps = null;
    this.viewStart = 0;
  }

  fitSelection(): void {
    const r = this.range;
    const len = r.out_s - r.in_s;
    if (len <= 0 || this.bodyWidth <= 0) return;
    if (!this.model.trim) {
      this.fitClip();
      return;
    }
    this.zoomTo(this.bodyWidth / len, r.in_s, 0);
  }

  /** Keeps the view valid after a resize. */
  clampView(): void {
    if (this.pps !== null && this.pps <= this.fitScale) this.pps = null;
    this.scrollTo(this.viewStart);
  }
}

export const editor = new Editor();
