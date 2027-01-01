// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// The export panel (ui-spec 7, architecture 14.2): the chosen preset, the plans of every preset
// for the current trim and mix, the destination, and the one export job with its progress.
// Nothing runs while the panel is closed or idle: plans are asked for 150 ms after a change,
// and the export events are listened to only while a job runs. Progress lives in `stage` and
// `fraction`, which only the action area reads.

import {
  backend,
  BackendError,
  type ExportDefaults,
  type ExportFinished,
  type ExportPlanRow,
  type ExportProgress,
  type ExportStage,
  type ExportStartArgs,
  type Unsubscribe,
} from '../api';
import {
  clampCustomMb,
  CUSTOM_MB_DEFAULT,
  DEFAULT_PRESET,
  defaultFileName,
  parsePresetString,
  planLine,
  PRESET_ROWS,
  presetFor,
  presetString,
  sameStage,
  trackMixes,
  type PlanLine,
  type PresetId,
} from '../export-presets';
import { batchExport, shareSource } from './batch-export.svelte';
import { editor } from './editor.svelte';
import { nav } from './nav.svelte';
import { updateSettings } from './settings-io';

/** Plans are refreshed this long after the last change (ms; behavior, not style). */
const PLAN_DELAY_MS = 150;
/** Id of the editor header's `Export…` button (focus returns to it when the panel closes). */
export const EXPORT_BUTTON_ID = 'editor-export-button';

export type ExportPhase = 'idle' | 'running' | 'done' | 'failed';

export interface ExportDone {
  output: string;
  bytes: number;
  copied: boolean;
  copyError: string | null;
}

export interface ExportFailure {
  message: string;
  details: string | null;
}

const FFMPEG_MISSING = new Set(['ffmpeg_not_found', 'ffmpeg_unusable']);

class ExportPanel {
  presetId: PresetId = $state(DEFAULT_PRESET);
  customMb = $state(CUSTOM_MB_DEFAULT);
  keepTracks = $state(true);
  /** The file name without `.mp4`. */
  fileName = $state('');
  copyToClipboard = $state(true);
  /** The folder shown. */
  dir = $state('');
  /** The folder sent: null means the settings' folder; else one the dialog returned. */
  dirArg: string | null = $state(null);
  /** Plans by row of PRESET_ROWS; null until known. */
  rows: (ExportPlanRow | null)[] = $state.raw(PRESET_ROWS.map(() => null));

  phase: ExportPhase = $state('idle');
  /** A stop was asked for and the job has not ended yet. */
  stopping = $state(false);
  /** The "Stop this export?" popover is open. */
  confirmStop = $state(false);
  /** The running job's stage and fraction (read by the action area only). */
  stage: ExportStage | null = $state.raw(null);
  fraction = $state(0);
  done: ExportDone | null = $state.raw(null);
  failure: ExportFailure | null = $state.raw(null);

  /** The user typed in the file name field: it no longer follows the preset. */
  private nameTouched = false;
  /** Preferences the daemon could not store, kept for the session. */
  private local: { preset?: string; copy?: boolean; dir?: string } = {};
  private job: number | null = null;
  private cancelWhenKnown = false;
  /** Events that arrived before export_start answered. */
  private early: (ExportProgress | ExportFinished)[] = [];
  private offEvents: Unsubscribe[] = [];
  private planTimer: ReturnType<typeof setTimeout> | null = null;
  private planGen = 0;
  private loadGen = 0;
  private inputsKey: string | null = null;
  private planClip: string | null = null;

  get selectedIndex(): number {
    return Math.max(
      0,
      PRESET_ROWS.findIndex((r) => r.id === this.presetId),
    );
  }

  /** The selected preset cannot work (its plan failed). */
  get selectedFails(): boolean {
    const row = this.rows[this.selectedIndex];
    return row !== null && row !== undefined && !row.ok;
  }

  /** An export runs (or is ending after a stop). */
  get busy(): boolean {
    return this.phase === 'running' || this.stopping;
  }

  get canExport(): boolean {
    return (
      !this.busy &&
      !batchExport.busy &&
      !editor.savingClip &&
      editor.open !== null &&
      !editor.ffmpegMissing &&
      this.fileName.trim() !== '' &&
      !this.selectedFails
    );
  }

  private clipName(): string {
    return (editor.open?.clip.file_name ?? '').replace(/\.mp4$/i, '');
  }

  private followName(): void {
    if (!this.nameTouched) this.fileName = defaultFileName(this.clipName(), this.presetId, this.customMb);
  }

  // -------------------------------------------------------------------------------------------
  // Opening and closing

  /** The panel opened: the stored preferences are read again (unless an export runs). */
  async opened(): Promise<void> {
    if (this.busy) return;
    this.phase = 'idle';
    this.done = null;
    this.failure = null;
    this.nameTouched = false;
    this.followName();
    const gen = ++this.loadGen;
    let d: ExportDefaults | null = null;
    try {
      d = await backend.exportDefaults();
    } catch (e) {
      const err = BackendError.from(e);
      backend.uiLog('warn', `export_defaults failed: ${err.code}: ${err.message}`);
    }
    if (gen !== this.loadGen || this.busy) return;
    const choice = parsePresetString(this.local.preset ?? d?.last_preset);
    this.presetId = choice.id;
    // The Custom size typed this session stays unless a custom preset was stored.
    if (choice.id === 'custom') this.customMb = choice.customMb;
    this.copyToClipboard = this.local.copy ?? d?.copy_to_clipboard ?? true;
    if (this.local.dir !== undefined) {
      this.dir = this.local.dir;
      this.dirArg = this.local.dir;
    } else {
      this.dir = d?.dir ?? '';
      this.dirArg = null;
    }
    this.followName();
  }

  /** The panel closed (or the editor was left): no timer stays behind. */
  closed(): void {
    if (this.planTimer !== null) clearTimeout(this.planTimer);
    this.planTimer = null;
    this.planGen++;
    this.loadGen++;
    this.inputsKey = null;
    this.confirmStop = false;
  }

  /** `Export…` and Ctrl+E: toggle the panel; while exporting, ask to stop. */
  toggle(): void {
    if (this.phase === 'running') {
      this.askStop();
      return;
    }
    if (editor.exportOpen) this.close();
    else if (editor.open && !editor.ffmpegMissing) editor.exportOpen = true;
  }

  /** Closes the panel and returns focus to `Export…`; while exporting, asks to stop. */
  close(): void {
    if (this.phase === 'running') {
      this.askStop();
      return;
    }
    editor.exportOpen = false;
    document.getElementById(EXPORT_BUTTON_ID)?.focus();
  }

  // -------------------------------------------------------------------------------------------
  // Choices

  select(id: PresetId): void {
    if (this.busy) return;
    this.presetId = id;
    this.followName();
    if (this.phase === 'done') this.phase = 'idle';
  }

  setCustomMb(mb: number): void {
    if (this.busy) return;
    this.customMb = clampCustomMb(mb);
    this.select('custom');
  }

  setKeepTracks(keep: boolean): void {
    if (this.busy) return;
    this.keepTracks = keep;
  }

  setName(name: string): void {
    this.fileName = name;
    this.nameTouched = true;
  }

  /** The second line of row `i`. */
  line(i: number): PlanLine {
    return planLine(this.rows[i] ?? null, PRESET_ROWS[i]?.id ?? 'full', this.keepTracks);
  }

  async pickFolder(): Promise<void> {
    if (this.busy) return;
    let dir: string | null;
    try {
      dir = await backend.exportPickFolder();
    } catch (e) {
      editor.status = { text: BackendError.from(e).message, tone: 'err', transient: true };
      return;
    }
    if (!dir) return;
    const picked = dir;
    this.dir = picked;
    this.dirArg = picked;
    const stored = await updateSettings('export.dir', (s) => {
      s.export.dir = picked;
    });
    if (stored) delete this.local.dir;
    else this.local.dir = picked;
  }

  // -------------------------------------------------------------------------------------------
  // Plans

  /** The trim, the crop, the mix or a plan-changing choice changed (called by the panel's effect). */
  inputsChanged(key: string): void {
    if (key === this.inputsKey) return;
    const first = this.inputsKey === null;
    this.inputsKey = key;
    if (!first && this.phase === 'done') this.phase = 'idle';
    const clip = editor.open?.clip.path ?? null;
    if (clip !== this.planClip) {
      this.planClip = clip;
      this.rows = PRESET_ROWS.map(() => null);
    }
    if (this.planTimer !== null) clearTimeout(this.planTimer);
    // The first plans are asked for at once; later ones 150 ms after the last change.
    const known = this.rows.some((r) => r !== null);
    this.planTimer = setTimeout(
      () => {
        this.planTimer = null;
        void this.fetchPlans();
      },
      known ? PLAN_DELAY_MS : 0,
    );
  }

  /** The clip on screen with its trim, crop and mix, as an export or a share takes them. */
  request() {
    const open = editor.open;
    if (!open) return null;
    return {
      input: open.clip.path,
      trim: editor.model.trim ? { ...editor.model.trim } : null,
      crop: editor.model.crop ? { ...editor.model.crop } : null,
      tracks: trackMixes(
        editor.model.lanes,
        open.tracks.map((t) => t.index),
      ),
    };
  }

  private async fetchPlans(): Promise<void> {
    const req = this.request();
    if (!req) return;
    const gen = ++this.planGen;
    const presets = PRESET_ROWS.map((r) => presetFor(r.id, this.customMb, this.keepTracks));
    try {
      const rows = await backend.exportPlans({ ...req, presets });
      if (gen === this.planGen) this.rows = PRESET_ROWS.map((_, i) => rows[i] ?? null);
    } catch (e) {
      if (gen !== this.planGen) return;
      const err = BackendError.from(e);
      if (FFMPEG_MISSING.has(err.code)) editor.ffmpegMissing = true;
      backend.uiLog('warn', `export_plans failed: ${err.code}: ${err.message}`);
    }
  }

  // -------------------------------------------------------------------------------------------
  // Running

  async start(): Promise<void> {
    const req = this.request();
    if (!req || !this.canExport) return;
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
    const args: ExportStartArgs = {
      ...req,
      preset: presetFor(this.presetId, this.customMb, this.keepTracks),
      file_stem: this.fileName.trim(),
      dir: this.dirArg,
      copy_to_clipboard: copy,
    };
    this.phase = 'running';
    this.stage = null;
    this.fraction = 0;
    this.done = null;
    this.failure = null;
    this.job = null;
    this.cancelWhenKnown = false;
    this.early = [];
    editor.exportLocked = true;
    editor.cropping = false;
    nav.leaveGuard = () => {
      this.askStop();
      return false;
    };
    this.offEvents = [
      backend.on('export.progress', (p) => this.onEvent(p)),
      backend.on('export.finished', (f) => this.onEvent(f)),
    ];
    backend.uiLog('info', `export: ${args.input} as ${preset} to ${args.dir ?? '(settings folder)'} name ${args.file_stem}`);
    try {
      const started = await backend.exportStart(args);
      this.job = started.job;
      const early = this.early;
      this.early = [];
      for (const ev of early) this.onEvent(ev);
      if (this.cancelWhenKnown && this.job !== null) void backend.exportCancel(started.job).catch(() => {});
    } catch (e) {
      const err = BackendError.from(e);
      backend.uiLog('warn', `export_start failed: ${err.code}: ${err.message}`);
      const stopped = this.stopping;
      this.release();
      this.stopping = false;
      if (stopped) {
        this.phase = 'idle';
      } else {
        this.phase = 'failed';
        this.failure = { message: err.message, details: null };
      }
    }
  }

  private onEvent(ev: ExportProgress | ExportFinished): void {
    if (this.job === null) {
      if (this.phase === 'running' || this.stopping) this.early.push(ev);
      return;
    }
    if (ev.job !== this.job) return;
    if ('stage' in ev) this.onProgress(ev);
    else this.onFinished(ev);
  }

  private onProgress(p: ExportProgress): void {
    if (this.phase !== 'running') return;
    if (sameStage(this.stage, p.stage)) {
      if (p.fraction > this.fraction) this.fraction = p.fraction;
    } else {
      this.stage = p.stage;
      this.fraction = p.fraction;
    }
  }

  private onFinished(f: ExportFinished): void {
    const stopped = this.stopping;
    this.release();
    this.stopping = false;
    this.job = null;
    if (f.ok) {
      // A stop that came too late: the file was saved, so say so.
      this.phase = 'done';
      this.done = { output: f.output, bytes: f.bytes, copied: f.copied, copyError: f.copy_error };
      backend.uiLog('info', `export done: ${f.output} (${f.bytes} bytes, copied ${f.copied})`);
    } else if (f.code === 'canceled' || stopped) {
      this.phase = 'idle';
    } else {
      this.phase = 'failed';
      this.failure = { message: f.message, details: f.details };
      backend.uiLog('warn', `export failed: ${f.code}: ${f.message}`);
    }
  }

  /** Unlocks the editor and stops listening. */
  private release(): void {
    for (const off of this.offEvents) off();
    this.offEvents = [];
    editor.exportLocked = false;
    nav.leaveGuard = null;
    this.confirmStop = false;
  }

  /** Cancel, Escape, Ctrl+E and the back button: the "Stop this export?" popover. */
  askStop(): void {
    if (this.phase === 'running') this.confirmStop = true;
  }

  /** `Stop export`: the action area is idle again; the job ends with `canceled`. */
  stop(): void {
    this.confirmStop = false;
    if (this.phase !== 'running') return;
    this.phase = 'idle';
    this.stopping = true;
    nav.leaveGuard = null;
    if (this.job === null) this.cancelWhenKnown = true;
    else void backend.exportCancel(this.job).catch(() => {});
  }

  /** `Done`. */
  dismiss(): void {
    if (this.phase === 'done' || this.phase === 'failed') this.phase = 'idle';
  }

  async reveal(): Promise<void> {
    if (!this.done) return;
    try {
      await backend.clipReveal(this.done.output);
    } catch (e) {
      editor.status = { text: BackendError.from(e).message, tone: 'err', transient: true };
    }
  }
}

export const exportPanel = new ExportPanel();

/** Shares the clip in the editor as it is trimmed, cropped and mixed on screen (ui-spec 5.6). */
export function shareOpenClip(): void {
  const open = editor.open;
  if (!open || exportPanel.busy) return;
  const path = open.clip.path;
  const live = () => {
    const now = exportPanel.request();
    return now?.input === path ? { trim: now.trim, crop: now.crop, tracks: now.tracks } : null;
  };
  void batchExport.share([{ ...shareSource(open.clip), live }]);
}
