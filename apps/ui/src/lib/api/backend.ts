// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// The Backend interface: everything the frontend asks of the outside world. tauri.ts
// implements it over Tauri commands and events, mock.ts with fixtures for a plain browser.

import type {
  AppInfo,
  BackendEvent,
  BackendEvents,
  BatchStartArgs,
  BatchStarted,
  BufferEstimate,
  ClipEntry,
  ClipOpen,
  ConnectionInfo,
  Crop,
  DeleteResult,
  EditState,
  ErrorCode,
  ExportDefaults,
  ExportPlanRow,
  ExportPlansArgs,
  ExportStartArgs,
  ExportStarted,
  FfmpegStatus,
  FileFilter,
  FilmstripInfo,
  HotkeyChecked,
  IpcError,
  LaunchArgs,
  LibraryListing,
  Method,
  ParamsOf,
  PeaksDto,
  ResultOf,
  SavePlan,
  Settings,
  SettingsInfo,
  Topic,
  Trim,
  UpdateStatus,
} from './types';

export type Unsubscribe = () => void;

export interface Backend {
  /** Which implementation this is. */
  readonly kind: 'tauri' | 'mock';
  /** One daemon request. Rejects with a BackendError. */
  request<M extends Method>(method: M, params?: ParamsOf<M>): Promise<ResultOf<M>>;
  /**
   * Declares interest in daemon event topics. Reference-counted across callers: the daemon is
   * subscribed to the union of all live subscriptions. Call the returned function to release.
   */
  subscribe(topics: readonly Topic[]): Unsubscribe;
  /** Listens to an event. Call the returned function to stop. */
  on<E extends BackendEvent>(event: E, handler: (payload: BackendEvents[E]) => void): Unsubscribe;
  /** The current daemon connection. */
  connection(): Promise<ConnectionInfo>;
  /** Starts the daemon. Rejects with a message if it cannot be started. */
  startDaemon(): Promise<void>;
  appInfo(): Promise<AppInfo>;
  /** The arguments this window was started with. */
  launchArgs(): Promise<LaunchArgs>;

  // The clip library. Each rejects with a BackendError (`{ code, message }`).
  /** Scans the clips directory. */
  libraryList(): Promise<LibraryListing>;
  /** Path of the cached thumbnail, made if missing. */
  libraryThumbnail(path: string): Promise<string>;
  /** The cached filmstrip, made if missing. */
  libraryFilmstrip(path: string): Promise<FilmstripInfo>;
  /** Renames a clip in its folder; `newName` without extension. */
  clipRename(path: string, newName: string): Promise<ClipEntry>;
  /** Moves clips to the Recycle Bin. */
  clipDelete(paths: string[]): Promise<DeleteResult>;
  /** Explorer with the file selected. */
  clipReveal(path: string): Promise<void>;
  /** Explorer with the files selected: one window per folder. Any existing files (exports too). */
  clipRevealMany(paths: string[]): Promise<void>;
  /** Puts files on the clipboard (as files). */
  clipCopyToClipboard(paths: string[]): Promise<void>;
  /** Opens the clips directory in Explorer; rejects with `missing` if it does not exist. */
  libraryOpenFolder(): Promise<void>;
  ffmpegStatus(): Promise<FfmpegStatus>;
  /** URL the page can load a local file from (the asset protocol). */
  fileUrl(path: string): string;

  // The editor. Each rejects with a BackendError.
  /** Opens a clip anywhere on disk: entry, tracks, saved edit state. Runs no FFmpeg. */
  clipOpen(path: string): Promise<ClipOpen>;
  /** Path of the cached `.m4a` of one audio track, made if missing; null for an empty track. */
  clipAudio(path: string, track: number): Promise<string | null>;
  /** Waveform peaks of one audio track, made if missing. */
  clipPeaks(path: string, track: number): Promise<PeaksDto>;
  /** Stores a clip's edit state (the untouched state deletes it); returns what was stored. */
  editSave(clipId: string, state: EditState): Promise<EditState>;
  /** What saving this trim and crop into the clip's file would keep. */
  clipSavePlan(path: string, trim: Trim | null, crop: Crop | null): Promise<SavePlan>;
  /**
   * Saves the trim and the crop into the clip's file for good, or with `asNew` as a new clip
   * beside it; the entry of the saved clip. A crop sends `clip.save-progress`.
   */
  clipSave(path: string, trim: Trim | null, crop: Crop | null, asNew: boolean): Promise<ClipEntry>;

  // Export (architecture 14.2). Each rejects with a BackendError.
  /** The export folder, the clipboard choice and the last preset from the settings. */
  exportDefaults(): Promise<ExportDefaults>;
  /** One plan row per preset; rejects only when FFmpeg is missing or unusable. */
  exportPlans(args: ExportPlansArgs): Promise<ExportPlanRow[]>;
  /** The folder dialog; null when canceled. A returned folder may be exported to this run. */
  exportPickFolder(): Promise<string | null>;
  /** Starts the one export job; progress and the end arrive as `export.*` events. */
  exportStart(args: ExportStartArgs): Promise<ExportStarted>;
  /**
   * Starts several clips as one job, one after the other (the same slot as `exportStart`);
   * progress and the end arrive as `export.batch-*` events.
   */
  exportStartBatch(args: BatchStartArgs): Promise<BatchStarted>;
  /** Asks a job (also a batch) to stop; it ends with a `canceled` finished event. */
  exportCancel(job: number): Promise<void>;

  // The settings page (architecture 14.3). None of these talks to the recorder.
  /** The recorder's buffer figures for settings as edited (sanitized first). */
  settingsEstimate(settings: Settings): Promise<BufferEstimate>;
  /** Checks a captured combination; rejects with `invalid_hotkey` and a sentence. */
  hotkeyCheck(text: string): Promise<HotkeyChecked>;
  /** The folder dialog opened at `start`; null when canceled. */
  pickFolder(start: string | null, title: string): Promise<string | null>;
  /** The file dialog for one kind of file; null when canceled. */
  pickFile(start: string | null, filter: FileFilter, title: string): Promise<string | null>;
  /** Forgets the FFmpeg detection (also a failure) and detects again. */
  ffmpegRecheck(): Promise<FfmpegStatus>;
  /** Default clips folder, logs folder, whether the license file is there. */
  settingsInfo(): Promise<SettingsInfo>;
  /** Opens the logs folder in Explorer. */
  openLogsFolder(): Promise<void>;
  /** Opens the export folder in Explorer; rejects with `missing` if it does not exist. */
  exportOpenFolder(): Promise<void>;
  /** Opens the license file; rejects with `not_found` when it is not there. */
  openNotices(): Promise<void>;
  /** A line for the UI log (debug builds, or with YOINK_UI_LOG set). Never rejects. */
  uiLog(level: 'info' | 'warn' | 'error', message: string): void;

  // Updates (D-57, ui-spec 4.3). The Rust side checks on its own once a day; everything it
  // learns arrives as `update.status` events.
  /** The update status now. Never rejects. */
  updateStatus(): Promise<UpdateStatus>;
  /**
   * A check the user asked for; resolves with the status after it. A network failure comes back
   * as `error` in the status. Rejects with `update_off`, or `busy` while a check or install runs.
   */
  updateCheck(): Promise<UpdateStatus>;
  /**
   * Starts downloading and installing `available`; resolves once started (the rest arrives as
   * status events). Rejects with `update_none`, `update_portable`, `update_off` or `busy` (its
   * message says why, such as a running export).
   */
  updateInstall(): Promise<void>;
  /** Opens the releases page in the browser. */
  updateOpenDownloadPage(): Promise<void>;

  // The window (ui-spec 4.2, D-49): the top bar's window controls. Dragging is done by the
  // `data-tauri-drag-region` attribute, not through here. None of these rejects.
  /** Minimizes the window. */
  windowMinimize(): Promise<void>;
  /** Maximizes the window, or restores it when it is maximized. */
  windowToggleMaximize(): Promise<void>;
  /** Closes the window as its native close button did (a close request: state saved, exit). */
  windowClose(): Promise<void>;
  /** Whether the window is maximized. */
  windowIsMaximized(): Promise<boolean>;
  /**
   * Calls `handler` with the maximized state now and whenever it may have changed (the page's
   * `resize` event: nothing runs while the window keeps its size). Call the returned function
   * to stop.
   */
  watchMaximized(handler: (maximized: boolean) => void): Unsubscribe;
}

/** A failed daemon request: the daemon's code and message, or a client code. */
export class BackendError extends Error implements IpcError {
  readonly code: ErrorCode;

  constructor(code: ErrorCode, message: string) {
    super(message);
    this.name = 'BackendError';
    this.code = code;
  }

  /** Wraps whatever a rejected request produced. */
  static from(e: unknown): BackendError {
    if (e instanceof BackendError) return e;
    if (typeof e === 'object' && e !== null && 'code' in e && 'message' in e) {
      const { code, message } = e as { code: unknown; message: unknown };
      if (typeof code === 'string' && typeof message === 'string') {
        return new BackendError(code as ErrorCode, message);
      }
    }
    return new BackendError('internal', e instanceof Error ? e.message : String(e));
  }
}

/**
 * Reference-counted topic subscriptions. `apply` receives the full, sorted topic set whenever
 * it changes.
 */
export class TopicSet {
  private readonly counts = new Map<Topic, number>();
  private current = '';

  constructor(private readonly apply: (topics: Topic[]) => void) {}

  add(topics: readonly Topic[]): Unsubscribe {
    const unique = [...new Set(topics)];
    for (const t of unique) this.counts.set(t, (this.counts.get(t) ?? 0) + 1);
    this.flush();
    let released = false;
    return () => {
      if (released) return;
      released = true;
      for (const t of unique) {
        const n = (this.counts.get(t) ?? 0) - 1;
        if (n > 0) this.counts.set(t, n);
        else this.counts.delete(t);
      }
      this.flush();
    };
  }

  topics(): Topic[] {
    return [...this.counts.keys()].sort();
  }

  private flush(): void {
    const topics = this.topics();
    const key = topics.join(',');
    if (key === this.current) return;
    this.current = key;
    this.apply(topics);
  }
}
