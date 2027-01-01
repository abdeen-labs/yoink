// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// Exporting several clips from the library (ui-spec 5.5, architecture 14.2): the choices of
// the export popover, what each size means for the chosen clips, and the one batch job with its
// progress and outcome. Module state, so a batch goes on while the user looks at another view.
// Each clip is exported with the trim and mix saved in the editor, as the editor would export
// it. The job is the backend's: one job at a time, also between clips.
//
// Sharing (5.6, D-61) is the same job with another destination: chat-sized copies that go to the
// clipboard and never to the export folder. It has no popover: the size is the one in Settings, and
// the bar can make the same copies again at another size afterwards.

import {
  backend,
  BackendError,
  type BatchFinished,
  type BatchProgress,
  type BatchResult,
  type BatchStartArgs,
  type ClipEntry,
  type Crop,
  type ExportPlanRow,
  type TrackMix,
  type Trim,
  type Unsubscribe,
} from '../api';
import { outcome, summarize, type BatchOutcome, type BatchSummary } from '../batch-export';
import { isUntouched, modelFrom } from '../edit-model';
import { DEFAULT_SHARE_SIZE, parseShareSize, shareOutcome, type ShareSize } from '../share';
import {
  clampCustomMb,
  CUSTOM_MB_DEFAULT,
  DEFAULT_PRESET,
  defaultFileName,
  parsePresetString,
  PRESET_ROWS,
  presetFor,
  presetString,
  trackMixes,
  type PresetId,
} from '../export-presets';
import { updateSettings } from './settings-io';

/** Plans are asked for again this long after the Custom size or a choice changed (ms). */
const PLAN_DELAY_MS = 150;
/** Clips read and planned at the same time while the popover opens. */
const PREPARE_AT_ONCE = 4;

/** One chosen clip, with what the editor saved for it and its plan for every size. */
export interface BatchClip {
  clip: ClipEntry;
  trim: Trim | null;
  crop: Crop | null;
  tracks: TrackMix[];
  /** It was trimmed or cropped or its sound changed in the editor. */
  edited: boolean;
  /** Its saved edits have been read. */
  opened: boolean;
  /** Plans in the order of PRESET_ROWS; null until known. */
  rows: (ExportPlanRow | null)[];
}

export type BatchPhase = 'idle' | 'running' | 'done';
/** What the job makes: files in the export folder, or copies to paste. */
export type BatchKind = 'export' | 'share';

/** The part of a clip that is exported or shared, and how its tracks are mixed. */
export interface ClipEdit {
  trim: Trim | null;
  crop: Crop | null;
  tracks: TrackMix[];
}

/** A clip to share. */
export interface ShareSource {
  path: string;
  title: string;
  /** Name of the copy, without `.mp4`. */
  stem: string;
  /** The edit on screen, when the clip is open in the editor; else the saved one is read. */
  live?: () => ClipEdit | null;
}

/** A clip that could not be exported, for the card that lists them. */
export interface BatchFailure {
  title: string;
  message: string;
}

export interface BatchDone {
  outcome: BatchOutcome;
  outputs: string[];
  failures: BatchFailure[];
  copied: boolean;
  copyError: string | null;
}

/** The file name of a clip without `.mp4`. */
function stemOf(c: ClipEntry): string {
  return c.file_name.replace(/\.mp4$/i, '');
}

/** What the editor saved for a clip (the whole clip as recorded when it saved nothing). */
async function savedEdit(path: string): Promise<ClipEdit & { edited: boolean }> {
  const o = await backend.clipOpen(path);
  const model = modelFrom(o.tracks, o.edit, o.duration_s, o);
  const tracks = trackMixes(
    model.lanes,
    o.tracks.map((t) => t.index),
  );
  return { trim: model.trim, crop: model.crop, tracks, edited: !isUntouched(model) };
}

export function shareSource(c: ClipEntry): ShareSource {
  return { path: c.path, title: c.title, stem: stemOf(c) };
}

class BatchExport {
  presetId: PresetId = $state(DEFAULT_PRESET);
  customMb = $state(CUSTOM_MB_DEFAULT);
  keepTracks = $state(true);
  copyToClipboard = $state(true);
  /** The folder shown. */
  dir = $state('');
  /** The folder sent: null means the settings' folder; else one the dialog returned. */
  dirArg: string | null = $state(null);
  /** The readable clips the popover was opened for, in grid order. */
  clips: BatchClip[] = $state.raw([]);
  /** Chosen files that cannot be read as clips (left out). */
  unreadable = $state(0);
  /** Plans could not be made at all (FFmpeg missing or unusable). */
  planError: string | null = $state(null);

  phase: BatchPhase = $state('idle');
  /** What the running or finished job is. */
  kind: BatchKind = $state('export');
  /** The size of shared copies. */
  shareSize: ShareSize = $state(DEFAULT_SHARE_SIZE);
  /** A stop was asked for and the job has not ended yet. */
  stopping = $state(false);
  /** The "Stop exporting?" popover is open. */
  confirmStop = $state(false);
  /** The clip being exported (index into the job's clips) and how many there are. */
  item = $state(0);
  items = $state(0);
  /** 0..1 of the clip being exported. */
  fraction = $state(0);
  done: BatchDone | null = $state.raw(null);

  /** Paths of the clips in the running job, so they are not deleted or renamed meanwhile. */
  private inputs = new Set<string>();
  /** Titles of the clips in the running job, by item. */
  private titles: string[] = [];
  private job: number | null = null;
  private cancelWhenKnown = false;
  private early: (BatchProgress | BatchFinished)[] = [];
  private offEvents: Unsubscribe[] = [];
  /** Preferences the recorder could not store, kept for the session. */
  private local: { preset?: string; copy?: boolean; dir?: string } = {};
  /** The clips shared last, to make them again at another size. */
  private shared: ShareSource[] = [];
  /** Clips of a share that could not be read, so they are not in its job. */
  private unread: BatchFailure[] = [];
  private gen = 0;
  private planTimer: ReturnType<typeof setTimeout> | null = null;

  /** A batch runs (or is ending after a stop). */
  get busy(): boolean {
    return this.phase === 'running';
  }

  get selectedIndex(): number {
    return Math.max(
      0,
      PRESET_ROWS.findIndex((r) => r.id === this.presetId),
    );
  }

  /** What size `i` of PRESET_ROWS means for all the clips. */
  summary(i: number): BatchSummary {
    return summarize(this.clips.map((c) => c.rows[i]));
  }

  /** Clips with saved edits. */
  get edited(): number {
    return this.clips.filter((c) => c.edited).length;
  }

  /** The clips the selected size works for. */
  private fitting(): BatchClip[] {
    const i = this.selectedIndex;
    return this.clips.filter((c) => c.rows[i]?.ok === true);
  }

  get canStart(): boolean {
    const s = this.summary(this.selectedIndex);
    return !this.busy && this.planError === null && s.pending === 0 && s.fit > 0;
  }

  /** Whether `path` belongs to the batch that runs. */
  includes(path: string): boolean {
    return this.busy && this.inputs.has(path);
  }

  // -------------------------------------------------------------------------------------------
  // The popover

  /**
   * The popover opened for `chosen` (in grid order): resolves once the preferences are read;
   * the clips are planned after that, a few at a time.
   */
  async prepare(chosen: ClipEntry[]): Promise<void> {
    if (this.busy) return;
    const gen = ++this.gen;
    const readable = chosen.filter((c) => c.readable);
    this.unreadable = chosen.length - readable.length;
    this.planError = null;
    this.clips = readable.map((clip) => ({
      clip,
      trim: null,
      crop: null,
      tracks: [],
      edited: false,
      opened: false,
      rows: PRESET_ROWS.map(() => null),
    }));
    if (this.phase === 'done') this.dismiss();
    try {
      const d = await backend.exportDefaults();
      if (gen !== this.gen) return;
      const choice = parsePresetString(this.local.preset ?? d.last_preset);
      this.presetId = choice.id;
      if (choice.id === 'custom') this.customMb = choice.customMb;
      this.copyToClipboard = this.local.copy ?? d.copy_to_clipboard;
      this.dir = this.local.dir ?? d.dir;
      this.dirArg = this.local.dir ?? null;
    } catch (e) {
      const err = BackendError.from(e);
      backend.uiLog('warn', `export_defaults failed: ${err.code}: ${err.message}`);
    }
    if (gen !== this.gen) return;
    void this.plan(gen);
  }

  /** The popover closed: no timer stays behind and late answers are dropped. */
  closed(): void {
    if (this.planTimer !== null) clearTimeout(this.planTimer);
    this.planTimer = null;
    this.gen++;
    this.confirmStop = false;
  }

  /** Reads each clip's saved edits (once) and asks for its plans, a few at a time. */
  private async plan(gen: number): Promise<void> {
    const presets = PRESET_ROWS.map((r) => presetFor(r.id, this.customMb, this.keepTracks));
    const paths = this.clips.map((c) => c.clip.path);
    let next = 0;
    const worker = async () => {
      while (next < paths.length) {
        const path = paths[next++];
        if (path === undefined) return;
        const current = this.clips.find((c) => c.clip.path === path);
        if (!current) continue;
        let { trim, crop, tracks, edited } = current;
        if (!current.opened) {
          try {
            ({ trim, crop, tracks, edited } = await savedEdit(path));
          } catch (e) {
            if (gen !== this.gen) return;
            // Gone or damaged since the listing: left out like a file that cannot be read.
            const err = BackendError.from(e);
            backend.uiLog('warn', `clip_open for export failed: ${err.code}: ${err.message}`);
            this.clips = this.clips.filter((c) => c.clip.path !== path);
            this.unreadable++;
            continue;
          }
        }
        let rows: ExportPlanRow[];
        try {
          rows = await backend.exportPlans({ input: path, trim, crop, tracks, presets });
        } catch (e) {
          if (gen !== this.gen) return;
          const err = BackendError.from(e);
          backend.uiLog('warn', `export_plans failed: ${err.code}: ${err.message}`);
          this.planError = err.message;
          return;
        }
        if (gen !== this.gen) return;
        this.clips = this.clips.map((c) =>
          c.clip.path === path ? { ...c, trim, crop, tracks, edited, opened: true, rows: PRESET_ROWS.map((_, i) => rows[i] ?? null) } : c,
        );
      }
    };
    await Promise.all(Array.from({ length: PREPARE_AT_ONCE }, worker));
  }

  /** The Custom size or Keep separate tracks changed: plans again shortly. */
  private replanSoon(): void {
    if (this.planTimer !== null) clearTimeout(this.planTimer);
    const gen = ++this.gen;
    this.clips = this.clips.map((c) => ({ ...c, rows: PRESET_ROWS.map(() => null) }));
    this.planTimer = setTimeout(() => {
      this.planTimer = null;
      void this.plan(gen);
    }, PLAN_DELAY_MS);
  }

  select(id: PresetId): void {
    if (this.busy) return;
    this.presetId = id;
  }

  setCustomMb(mb: number): void {
    if (this.busy) return;
    const v = clampCustomMb(mb);
    this.presetId = 'custom';
    if (v === this.customMb) return;
    this.customMb = v;
    this.replanSoon();
  }

  setKeepTracks(keep: boolean): void {
    if (this.busy || keep === this.keepTracks) return;
    this.keepTracks = keep;
    this.replanSoon();
  }

  async pickFolder(): Promise<string | null> {
    if (this.busy) return null;
    let dir: string | null;
    try {
      dir = await backend.exportPickFolder();
    } catch (e) {
      return BackendError.from(e).message;
    }
    if (!dir) return null;
    const picked = dir;
    this.dir = picked;
    this.dirArg = picked;
    const stored = await updateSettings('export.dir', (s) => {
      s.export.dir = picked;
    });
    if (stored) delete this.local.dir;
    else this.local.dir = picked;
    return null;
  }

  // -------------------------------------------------------------------------------------------
  // Running

  /** Starts the clips the selected size works for. */
  async start(): Promise<void> {
    if (!this.canStart) return;
    const fitting = this.fitting();
    const preset = presetString({ id: this.presetId, customMb: this.customMb });
    const copy = this.copyToClipboard;
    void updateSettings('export.last_preset and export.copy_to_clipboard', (s) => {
      s.export.last_preset = preset;
      s.export.copy_to_clipboard = copy;
    }).then((stored) => {
      if (stored) {
        delete this.local.preset;
        delete this.local.copy;
      } else {
        this.local.preset = preset;
        this.local.copy = copy;
      }
    });
    const args: BatchStartArgs = {
      items: fitting.map((c) => ({
        input: c.clip.path,
        trim: c.trim ? { ...c.trim } : null,
        crop: c.crop ? { ...c.crop } : null,
        tracks: c.tracks.map((t) => ({ ...t })),
        file_stem: defaultFileName(stemOf(c.clip), this.presetId, this.customMb),
      })),
      preset: presetFor(this.presetId, this.customMb, this.keepTracks),
      dir: this.dirArg,
      copy_to_clipboard: copy,
    };
    this.begin(
      'export',
      fitting.map((c) => c.clip),
    );
    backend.uiLog('info', `export: ${args.items.length} clips as ${preset} to ${args.dir ?? '(settings folder)'}`);
    await this.launch(args, 'No clips were exported');
  }

  /**
   * Makes copies of `sources` to paste into a chat: at `size` (the one in Settings without it), with
   * their edits, and onto the clipboard when they are all made.
   */
  async share(sources: ShareSource[], size?: ShareSize): Promise<void> {
    if (this.busy || sources.length === 0) return;
    this.begin('share', sources);
    this.shared = sources;
    this.unread = [];
    if (size) this.shareSize = size;
    else {
      try {
        this.shareSize = parseShareSize((await backend.exportDefaults()).share_preset);
      } catch (e) {
        const err = BackendError.from(e);
        backend.uiLog('warn', `export_defaults failed: ${err.code}: ${err.message}`);
      }
    }
    const items: BatchStartArgs['items'] = [];
    const titles: string[] = [];
    for (const s of sources) {
      if (this.stopping) break;
      try {
        const { trim, crop, tracks } = s.live?.() ?? (await savedEdit(s.path));
        items.push({
          input: s.path,
          trim: trim ? { ...trim } : null,
          crop: crop ? { ...crop } : null,
          tracks: tracks.map((t) => ({ ...t })),
          file_stem: s.stem,
        });
        titles.push(s.title);
      } catch (e) {
        const err = BackendError.from(e);
        backend.uiLog('warn', `clip_open for sharing failed: ${err.code}: ${err.message}`);
        this.unread.push({ title: s.title, message: err.message });
      }
    }
    if (this.stopping) {
      this.release();
      this.stopping = false;
      this.phase = 'idle';
      return;
    }
    this.titles = titles;
    if (items.length === 0) {
      this.release();
      this.finishShare([], false, false, null);
      return;
    }
    backend.uiLog('info', `share: ${items.length} clips as ${this.shareSize}`);
    await this.launch(
      // One mixed track also at Full quality: chats play only the first one.
      { items, preset: presetFor(this.shareSize, 0, false), dir: null, copy_to_clipboard: true, share: true },
      sources.length === 1 ? 'Could not share clip' : 'Could not share clips',
    );
  }

  /** Another size on the bar, for these clips only: they are made again. */
  setShareSize(size: ShareSize): void {
    void this.share(this.shared, size);
  }

  shareAgain(): Promise<void> {
    return this.share(this.shared, this.shareSize);
  }

  /** The job for `clips` begins: from here on the bar shows it. */
  private begin(kind: BatchKind, clips: readonly { path: string; title: string }[]): void {
    this.closed();
    this.kind = kind;
    this.phase = 'running';
    this.stopping = false;
    this.item = 0;
    this.items = clips.length;
    this.fraction = 0;
    this.done = null;
    this.job = null;
    this.cancelWhenKnown = false;
    this.early = [];
    this.inputs = new Set(clips.map((c) => c.path));
    this.titles = clips.map((c) => c.title);
  }

  /** Starts the backend's job. `refused` is the headline when it does not start. */
  private async launch(args: BatchStartArgs, refused: string): Promise<void> {
    this.offEvents = [
      backend.on('export.batch-progress', (p) => this.onEvent(p)),
      backend.on('export.batch-finished', (f) => this.onEvent(f)),
    ];
    try {
      const started = await backend.exportStartBatch(args);
      this.job = started.job;
      const early = this.early;
      this.early = [];
      for (const ev of early) this.onEvent(ev);
      if (this.cancelWhenKnown && this.job !== null) void backend.exportCancel(started.job).catch(() => {});
    } catch (e) {
      const err = BackendError.from(e);
      backend.uiLog('warn', `export_start_batch failed: ${err.code}: ${err.message}`);
      this.release();
      if (this.stopping) {
        this.stopping = false;
        this.phase = 'idle';
        return;
      }
      this.phase = 'done';
      this.done = {
        outcome: { headline: refused, size: null, problem: err.message, saved: 0, failed: 0, success: false },
        outputs: [],
        failures: [],
        copied: false,
        copyError: null,
      };
    }
  }

  private onEvent(ev: BatchProgress | BatchFinished): void {
    if (this.job === null) {
      if (this.phase === 'running') this.early.push(ev);
      return;
    }
    if (ev.job !== this.job) return;
    if ('results' in ev) this.onFinished(ev);
    else this.onProgress(ev);
  }

  private onProgress(p: BatchProgress): void {
    if (this.phase !== 'running') return;
    if (p.item !== this.item) {
      this.item = p.item;
      this.fraction = p.fraction;
    } else if (p.fraction > this.fraction) {
      this.fraction = p.fraction;
    }
  }

  private onFinished(f: BatchFinished): void {
    this.release();
    this.job = null;
    this.stopping = false;
    if (this.kind === 'share') {
      this.finishShare(f.results, f.canceled, f.copied, f.copy_error);
      return;
    }
    const o = outcome(f.results, this.items, f.canceled);
    const failures: BatchFailure[] = [];
    const outputs: string[] = [];
    for (const r of f.results) {
      if (r.ok) outputs.push(r.output);
      else failures.push({ title: this.titles[r.item] ?? '', message: r.message });
    }
    backend.uiLog(
      'info',
      `export batch done: ${outputs.length} saved, ${failures.length} failed${f.canceled ? ', stopped' : ''}, copied ${f.copied}`,
    );
    if (!o) {
      this.phase = 'idle';
      this.done = null;
      return;
    }
    this.phase = 'done';
    this.done = { outcome: o, outputs, failures, copied: f.copied, copyError: f.copy_error };
  }

  /** The end of a share: the results of its job, and the clips that never got into it. */
  private finishShare(results: BatchResult[], canceled: boolean, copied: boolean, copyError: string | null): void {
    const failures = [...this.unread];
    const outputs: string[] = [];
    for (const r of results) {
      if (r.ok) outputs.push(r.output);
      else failures.push({ title: this.titles[r.item] ?? '', message: r.message });
    }
    const unread = this.unread.map((u): BatchResult => ({ item: -1, ok: false, code: 'not_found', message: u.message, details: null }));
    backend.uiLog('info', `share done: ${outputs.length} made, ${failures.length} failed${canceled ? ', stopped' : ''}, copied ${copied}`);
    const o = shareOutcome([...unread, ...results], this.shared.length, canceled, copied, copyError);
    this.phase = o ? 'done' : 'idle';
    this.done = o ? { outcome: o, outputs, failures, copied, copyError } : null;
  }

  /** The view with the bar is left: a finished share has been seen. */
  seen(): void {
    if (this.kind === 'share') this.dismiss();
  }

  /** Stops listening and forgets the running job's clips. */
  private release(): void {
    for (const off of this.offEvents) off();
    this.offEvents = [];
    this.inputs = new Set();
    this.confirmStop = false;
  }

  askStop(): void {
    if (this.phase === 'running' && !this.stopping) this.confirmStop = true;
  }

  /** `Stop export`: the clip being exported is dropped and no further one starts. */
  stop(): void {
    this.confirmStop = false;
    if (this.phase !== 'running' || this.stopping) return;
    this.stopping = true;
    if (this.job === null) this.cancelWhenKnown = true;
    else void backend.exportCancel(this.job).catch(() => {});
  }

  /** `Done`. */
  dismiss(): void {
    if (this.phase === 'done') {
      this.phase = 'idle';
      this.done = null;
    }
  }

  /** Explorer with the exported files selected; resolves with an error message, if any. */
  async reveal(): Promise<string | null> {
    const outputs = this.done?.outputs ?? [];
    if (outputs.length === 0) return null;
    try {
      await backend.clipRevealMany(outputs);
      return null;
    } catch (e) {
      return BackendError.from(e).message;
    }
  }
}

export const batchExport = new BatchExport();
