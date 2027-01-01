// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// Backend over Tauri commands and events (apps/ui/src-tauri/src/commands.rs).

import { convertFileSrc, invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';

import { BackendError, TopicSet, type Backend, type Unsubscribe } from './backend';
import type {
  AppInfo,
  BackendEvent,
  BatchStarted,
  BackendEvents,
  BufferEstimate,
  ClipEntry,
  ClipOpen,
  ConnectionInfo,
  DeleteResult,
  EditState,
  ExportDefaults,
  ExportPlanRow,
  ExportStarted,
  FfmpegStatus,
  FilmstripInfo,
  HotkeyChecked,
  LaunchArgs,
  LibraryListing,
  Method,
  ParamsOf,
  PeaksDto,
  SavePlan,
  ResultOf,
  SettingsInfo,
  Topic,
  UpdateStatus,
} from './types';

/**
 * Tauri event name of a Backend event. Daemon events arrive as `daemon://<event>` with
 * characters Tauri does not allow in event names (the `.` of `clip.saved`) replaced by `_`.
 */
function tauriEventName(event: BackendEvent): string {
  if (event === 'launch') return 'app://launch';
  if (event === 'clip.save-progress') return 'clip://save-progress';
  if (event === 'export.progress') return 'export://progress';
  if (event === 'export.finished') return 'export://finished';
  if (event === 'export.batch-progress') return 'export://batch-progress';
  if (event === 'export.batch-finished') return 'export://batch-finished';
  if (event === 'update.status') return 'update://status';
  return `daemon://${event.replace(/[^A-Za-z0-9\-/:_]/g, '_')}`;
}

export function createTauriBackend(): Backend {
  const topics = new TopicSet((set: Topic[]) => {
    invoke('daemon_subscribe', { topics: set }).catch((e: unknown) => {
      console.warn('daemon_subscribe failed', e);
    });
  });

  return {
    kind: 'tauri',

    async request<M extends Method>(method: M, params?: ParamsOf<M>): Promise<ResultOf<M>> {
      try {
        return await invoke<ResultOf<M>>('daemon_request', { method, params: params ?? {} });
      } catch (e) {
        throw BackendError.from(e);
      }
    },

    subscribe(list: readonly Topic[]): Unsubscribe {
      return topics.add(list);
    },

    on<E extends BackendEvent>(event: E, handler: (payload: BackendEvents[E]) => void): Unsubscribe {
      let stopped = false;
      let unlisten: UnlistenFn | null = null;
      listen<BackendEvents[E]>(tauriEventName(event), (e) => {
        if (!stopped) handler(e.payload);
      }).then(
        (fn) => {
          if (stopped) fn();
          else unlisten = fn;
        },
        (e: unknown) => console.warn(`listen ${event} failed`, e),
      );
      return () => {
        stopped = true;
        unlisten?.();
        unlisten = null;
      };
    },

    connection(): Promise<ConnectionInfo> {
      return invoke<ConnectionInfo>('daemon_connection');
    },

    async startDaemon(): Promise<void> {
      try {
        await invoke('daemon_start');
      } catch (e) {
        throw new Error(typeof e === 'string' ? e : String(e));
      }
    },

    appInfo(): Promise<AppInfo> {
      return invoke<AppInfo>('app_info');
    },

    launchArgs(): Promise<LaunchArgs> {
      return invoke<LaunchArgs>('launch_args');
    },

    libraryList: () => command<LibraryListing>('library_list'),
    libraryThumbnail: (path) => command<string>('library_thumbnail', { path }),
    libraryFilmstrip: (path) => command<FilmstripInfo>('library_filmstrip', { path }),
    clipRename: (path, newName) => command<ClipEntry>('clip_rename', { path, newName }),
    clipDelete: (paths) => command<DeleteResult>('clip_delete', { paths }),
    clipReveal: (path) => command<void>('clip_reveal', { path }),
    clipRevealMany: (paths) => command<void>('clip_reveal_many', { paths }),
    clipCopyToClipboard: (paths) => command<void>('clip_copy_to_clipboard', { paths }),
    libraryOpenFolder: () => command<void>('library_open_folder'),
    ffmpegStatus: () => command<FfmpegStatus>('ffmpeg_status'),
    fileUrl: (path) => convertFileSrc(path),

    clipOpen: (path) => command<ClipOpen>('clip_open', { path }),
    clipAudio: (path, track) => command<string | null>('clip_audio', { path, track }),
    clipPeaks: (path, track) => command<PeaksDto>('clip_peaks', { path, track }),
    editSave: (clipId, state) => command<EditState>('edit_save', { clipId, state }),
    clipSavePlan: (path, trim, crop) => command<SavePlan>('clip_save_plan', { path, trim, crop }),
    clipSave: (path, trim, crop, asNew) => command<ClipEntry>('clip_save', { path, trim, crop, asNew }),
    uiLog: (level, message) => {
      invoke('ui_log', { level, message }).catch(() => {});
    },

    exportDefaults: () => command<ExportDefaults>('export_defaults'),
    exportPlans: (args) => command<ExportPlanRow[]>('export_plans', { args }),
    exportPickFolder: () => command<string | null>('export_pick_folder'),
    exportStart: (args) => command<ExportStarted>('export_start', { args }),
    exportStartBatch: (args) => command<BatchStarted>('export_start_batch', { args }),
    exportCancel: (job) => command<void>('export_cancel', { job }),

    settingsEstimate: (settings) => command<BufferEstimate>('settings_estimate', { settings }),
    hotkeyCheck: (text) => command<HotkeyChecked>('hotkey_check', { text }),
    pickFolder: (start, title) => command<string | null>('pick_folder', { start, title }),
    pickFile: (start, filter, title) => command<string | null>('pick_file', { start, filter, title }),
    ffmpegRecheck: () => command<FfmpegStatus>('ffmpeg_recheck'),
    settingsInfo: () => command<SettingsInfo>('settings_info'),
    openLogsFolder: () => command<void>('open_logs_folder'),
    exportOpenFolder: () => command<void>('export_open_folder'),
    openNotices: () => command<void>('open_notices'),

    updateStatus: () => command<UpdateStatus>('update_status'),
    updateCheck: () => command<UpdateStatus>('update_check'),
    updateInstall: () => command<void>('update_install'),
    updateOpenDownloadPage: () => command<void>('update_open_download_page'),

    // Tauri's own window commands; the capability grants exactly these (capabilities/default.json).
    windowMinimize: () => windowAction('minimize', () => getCurrentWindow().minimize()),
    windowToggleMaximize: () => windowAction('toggle maximize', () => getCurrentWindow().toggleMaximize()),
    // `close` sends the close request (CloseRequested in main.rs), like the native button did.
    windowClose: () => windowAction('close', () => getCurrentWindow().close()),
    windowIsMaximized: async () => {
      try {
        return await getCurrentWindow().isMaximized();
      } catch (e) {
        console.warn('isMaximized failed', e);
        return false;
      }
    },
    watchMaximized(handler: (maximized: boolean) => void): Unsubscribe {
      let stopped = false;
      // Coalesce resize bursts onto a short trailing timer so dragging a window border does not
      // fire back-to-back IPC round-trips on every resize pixel.
      let asking = false;
      let again = false;
      let timer: ReturnType<typeof setTimeout> | null = null;
      const ask = (): void => {
        if (stopped) return;
        if (asking) {
          again = true;
          return;
        }
        asking = true;
        getCurrentWindow()
          .isMaximized()
          .then(
            (m) => {
              if (!stopped) handler(m);
            },
            (e: unknown) => console.warn('isMaximized failed', e),
          )
          .finally(() => {
            asking = false;
            if (again) {
              again = false;
              ask();
            }
          });
      };
      const onResize = (): void => {
        if (timer !== null) clearTimeout(timer);
        timer = setTimeout(() => {
          timer = null;
          ask();
        }, 60);
      };
      window.addEventListener('resize', onResize);
      ask();
      return () => {
        stopped = true;
        if (timer !== null) clearTimeout(timer);
        window.removeEventListener('resize', onResize);
      };
    },
  };
}

/** One window action; a failure is logged, never thrown (the button simply does nothing). */
async function windowAction(what: string, action: () => Promise<void>): Promise<void> {
  try {
    await action();
  } catch (e) {
    console.warn(`window ${what} failed`, e);
  }
}

/** One UI backend command; rejects with a BackendError. */
async function command<T>(name: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(name, args);
  } catch (e) {
    throw BackendError.from(e);
  }
}
