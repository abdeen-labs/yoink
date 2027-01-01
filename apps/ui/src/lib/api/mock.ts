// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// A Backend with fixtures, used when the page runs in a plain browser (`npm run dev`).
// `?mock=buffering|game|sound-only|paused|waiting|starting|error|nodaemon` selects the recorder
// situation (with an empty library; `sound-only`: a game in exclusive fullscreen has the screen to
// itself, warning `picture_hidden`); `?mock=library|library-1000|library-empty|library-missing|library-unreadable|
// library-noffmpeg` selects a library situation (with a buffering recorder). See mock-library.ts.
// `?mock=editor|editor-noffmpeg|editor-silent|editor-long|editor-edited|editor-missing` opens the
// editor on real test media (npm run dev:media). See mock-editor.ts. `?mock=editor-export` opens it
// with the export panel open; `&export=normal|retry|fail|clipboard|collide` picks how the next
// export ends. See mock-export.ts. `?mock=settings` opens the Settings view; `&settings=...` adds
// switches (nodaemon, refuse, hotkey-taken, noffmpeg, long-path, game-output, outputs, same-output,
// output-gone). See mock-settings.ts. `&update=available|portable|off|uptodate|never|error|busy`
// picks the update situation (any view; an installed copy with 0.2.0 available when not given).
// See mock-update.ts.
// The stats (1 Hz) and meters (10 Hz) streams run only while something subscribes to them,
// like the real daemon.

import { BackendError, TopicSet, type Backend, type Unsubscribe } from './backend';
import { createMockEditor, editorScenarios, type EditorScenario } from './mock-editor';
import { createMockExport, exportOutcomes, type ExportOutcome } from './mock-export';
import { createMockLibrary, libraryScenarios, mockClipPath, mockFileUrl, type LibraryScenario } from './mock-library';
import { createMockSettings, pickSettingsSwitches } from './mock-settings';
import { createMockUpdate, pickUpdateScenario } from './mock-update';
import { defaultSettings } from '../settings-defaults';
import type {
  AppInfo,
  BackendEvent,
  BackendEvents,
  ClipSaved,
  ConnectionInfo,
  LaunchArgs,
  LaunchView,
  Meters,
  Method,
  ParamsOf,
  RecorderStatus,
  ResultOf,
  Settings,
  Stats,
  Topic,
  TrackRole,
} from './types';

export const mockScenarios = [
  'buffering',
  'game',
  'sound-only',
  'paused',
  'waiting',
  'starting',
  'error',
  'nodaemon',
] as const;
export type MockScenario = (typeof mockScenarios)[number];

/** Simulated latency of a request. */
const LATENCY_MS = 30;
/** `clip.save` answers after this long. */
const SAVE_MS = 200;
const STATS_PERIOD_MS = 1000;
const METERS_PERIOD_MS = 100;

const CLIPS_DIR = 'C:\\Users\\me\\Videos\\Yoink';

/** The recorder status of a scenario (`null` for `nodaemon`). */
export function statusFixture(scenario: MockScenario): RecorderStatus | null {
  const base: RecorderStatus = {
    state: 'buffering',
    error: null,
    paused_reason: null,
    warnings: [],
    game: null,
    video: {
      width: 1920,
      height: 1080,
      fps: 60,
      bitrate_kbps: 20000,
      encoder: 'NVIDIA H.264 Encoder MFT',
      source_hdr: false,
    },
    buffer: { seconds: 30, seconds_filled: 30, bytes: 71234567, max_bytes: 131072000 },
    audio: {
      game: { enabled: true, feeds: 3, description: 'All apps except Comms (3)' },
      comms: { enabled: true, feeds: 1, description: 'Discord' },
      mic: { enabled: true, feeds: 1, description: 'Microphone (USB Audio)' },
    },
    hotkey: { combo: 'Alt+S', registered: true, mode: 'register' },
    folder_hotkey: null,
    clips_dir: CLIPS_DIR,
  };
  switch (scenario) {
    case 'buffering':
      return base;
    case 'game':
      return {
        ...base,
        game: { name: 'Counter-Strike 2', exe: 'cs2.exe', pid: 1234 },
        audio: { ...base.audio, game: { enabled: true, feeds: 1, description: 'Counter-Strike 2' } },
      };
    case 'sound-only':
      return {
        ...base,
        warnings: ['picture_hidden'],
        game: { name: 'Geometry Dash', exe: 'GeometryDash.exe', pid: 4321 },
        audio: { ...base.audio, game: { enabled: true, feeds: 1, description: 'Geometry Dash' } },
      };
    case 'paused':
      return {
        ...base,
        state: 'paused',
        paused_reason: 'user',
        buffer: { ...base.buffer, seconds_filled: 0, bytes: 0 },
      };
    case 'waiting':
      return {
        ...base,
        state: 'waiting',
        video: null,
        buffer: { ...base.buffer, seconds_filled: 0, bytes: 0 },
      };
    case 'starting':
      return {
        ...base,
        state: 'starting',
        video: null,
        buffer: { ...base.buffer, seconds_filled: 0, bytes: 0 },
      };
    case 'error':
      return {
        ...base,
        state: 'error',
        error: {
          code: 'capture_failed',
          message: 'Display capture could not start because the display was disconnected.',
        },
        video: null,
        buffer: { ...base.buffer, seconds_filled: 0, bytes: 0 },
      };
    case 'nodaemon':
      return null;
  }
}

export function statsFixture(): Stats {
  return {
    cpu_core_percent: 1.9,
    cpu_total_percent: 0.12,
    working_set_bytes: 104857600,
    private_bytes: 157286400,
    ring_bytes: 71234567,
    gpu_encode_percent: 6,
    gpu_3d_percent: 0.4,
    fps_encoded: 60,
    frames_repeated: 12,
    frames_dropped: 0,
    encode_ms_avg: 1.4,
    encode_ms_max: 3.1,
    audio_gaps: 0,
    audio_late: 0,
    uptime_s: 3600,
  };
}

/** `?mock=settings`: the Settings view (see mock-settings.ts for its switches). */
function isSettingsMock(search: string): boolean {
  return new URLSearchParams(search).get('mock') === 'settings';
}

function pickScenario(search: string): MockScenario {
  const v = new URLSearchParams(search).get('mock');
  if (isSettingsMock(search)) return pickSettingsSwitches(search).has('nodaemon') ? 'nodaemon' : 'game';
  return (mockScenarios as readonly string[]).includes(v ?? '') ? (v as MockScenario) : 'buffering';
}

function pickLibraryScenario(search: string): LibraryScenario | null {
  const v = new URLSearchParams(search).get('mock');
  if (isSettingsMock(search)) return 'library';
  return (libraryScenarios as readonly string[]).includes(v ?? '') ? (v as LibraryScenario) : null;
}

function pickEditorScenario(search: string): EditorScenario | null {
  const v = new URLSearchParams(search).get('mock');
  return (editorScenarios as readonly string[]).includes(v ?? '') ? (v as EditorScenario) : null;
}

function pickExportOutcome(search: string): ExportOutcome {
  const v = new URLSearchParams(search).get('export');
  return (exportOutcomes as readonly string[]).includes(v ?? '') ? (v as ExportOutcome) : 'normal';
}

function pickLaunch(search: string, editorClip: string | null): LaunchArgs {
  if (editorClip) return { view: 'editor', clip: editorClip };
  if (isSettingsMock(search)) return { view: 'settings', clip: null };
  const q = new URLSearchParams(search);
  const view = q.get('view');
  const views: readonly LaunchView[] = ['clips', 'settings', 'editor'];
  return {
    view: views.includes(view as LaunchView) ? (view as LaunchView) : 'clips',
    clip: q.get('clip'),
  };
}

const delay = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** Slowly wandering levels so the meters look alive. */
class LevelWalk {
  private level: number;

  constructor(
    private readonly center: number,
    private readonly spread: number,
    private readonly burst = 0,
  ) {
    this.level = center;
  }

  next(): [number, number] {
    this.level += (Math.random() - 0.5) * this.spread;
    this.level += (this.center - this.level) * 0.15;
    let l = this.level;
    if (this.burst > 0 && Math.random() < this.burst) l = -0.4;
    const left = Math.min(0, l);
    const right = Math.min(0, l + (Math.random() - 0.5) * 2);
    return [left, right];
  }
}

export function createMockBackend(search: string): Backend {
  const scenario = pickScenario(search);
  const library = createMockLibrary(pickLibraryScenario(search));
  const editorScenario = pickEditorScenario(search);
  const editor = createMockEditor(editorScenario, library);
  let status = statusFixture(scenario);
  let connection: ConnectionInfo = status
    ? { connected: true, daemon_version: '0.1.0', profile: 'mock' }
    : { connected: false };
  const settings = defaultSettings();
  const stats = statsFixture();
  const handlers = new Map<BackendEvent, Set<(payload: never) => void>>();
  let statsTimer: ReturnType<typeof setInterval> | null = null;
  let metersTimer: ReturnType<typeof setInterval> | null = null;
  let subscribed: Topic[] = [];
  let beforePause: RecorderStatus | null = null;
  const exporter = createMockExport({
    outcome: pickExportOutcome(search),
    settings: () => settings,
    clipsDir: CLIPS_DIR,
    open: (path) => editor.clipOpen(path),
    progress: (p) => emit('export.progress', p),
    finished: (f) => emit('export.finished', f),
    batchProgress: (p) => emit('export.batch-progress', p),
    batchFinished: (f) => emit('export.batch-finished', f),
  });
  const settingsMock = createMockSettings(pickSettingsSwitches(isSettingsMock(search) ? search : ''), {
    settings,
    status: () => status,
    setStatus: (s) => setStatus(s),
  });
  const updater = createMockUpdate(pickUpdateScenario(search), (s) => emit('update.status', s));
  // The status follows the settings (replay length, resolution, frame rate, buffer limit, mic).
  if (status) status = settingsMock.follow(status);
  const walks: Record<TrackRole, LevelWalk> = {
    game: new LevelWalk(-16, 6, 0.01),
    comms: new LevelWalk(-30, 10),
    mic: new LevelWalk(-38, 8),
  };

  function emit<E extends BackendEvent>(event: E, payload: BackendEvents[E]): void {
    const set = handlers.get(event);
    if (!set) return;
    for (const h of [...set]) (h as (p: BackendEvents[E]) => void)(payload);
  }

  function audible(role: TrackRole): boolean {
    return status !== null && status.state === 'buffering' && status.audio[role].enabled;
  }

  function meters(): Meters {
    const silent: [number, number] = [-120, -120];
    return {
      game: audible('game') ? walks.game.next() : silent,
      comms: audible('comms') ? walks.comms.next() : silent,
      mic: audible('mic') ? walks.mic.next() : silent,
    };
  }

  function tickStats(): Stats {
    if (status?.state === 'buffering') {
      stats.cpu_total_percent = 0.1 + Math.random() * 0.05;
      stats.cpu_core_percent = stats.cpu_total_percent * 16;
      stats.encode_ms_avg = 1.3 + Math.random() * 0.2;
      stats.encode_ms_max = 2.8 + Math.random() * 0.6;
      stats.gpu_encode_percent = 14 + Math.random() * 3;
      stats.gpu_3d_percent = Math.random() * 0.8;
      stats.working_set_bytes = 121e6 + Math.round(Math.random() * 3e6);
      if (Math.random() < 0.3) stats.frames_repeated += 1;
      stats.ring_bytes = status.buffer.bytes;
    } else {
      stats.cpu_total_percent = 0.01;
      stats.encode_ms_avg = 0;
      stats.encode_ms_max = 0;
      stats.gpu_encode_percent = 0;
      stats.ring_bytes = status?.buffer.bytes ?? 0;
    }
    stats.uptime_s += 1;
    return { ...stats };
  }

  /** Starts and stops the streams to match the subscription, like the daemon does. */
  function applyTopics(topics: Topic[]): void {
    subscribed = topics;
    // For checks from the console: what the page holds now, and every change.
    const m = window.__yoinkMock;
    if (m) {
      m.topics = [...topics];
      (m.topicLog ??= []).push(topics.join(','));
    }
    const live = connection.connected;
    const wantStats = live && topics.includes('stats');
    const wantMeters = live && topics.includes('meters');
    if (wantStats && !statsTimer) {
      statsTimer = setInterval(() => emit('stats', tickStats()), STATS_PERIOD_MS);
    } else if (!wantStats && statsTimer) {
      clearInterval(statsTimer);
      statsTimer = null;
    }
    if (wantMeters && !metersTimer) {
      metersTimer = setInterval(() => emit('meters', meters()), METERS_PERIOD_MS);
    } else if (!wantMeters && metersTimer) {
      clearInterval(metersTimer);
      metersTimer = null;
    }
  }

  const topics = new TopicSet(applyTopics);

  function setStatus(next: RecorderStatus): void {
    status = settingsMock.follow(next);
    if (subscribed.includes('status')) emit('status', status);
  }

  function requireStatus(): RecorderStatus {
    if (!connection.connected || !status) {
      throw new BackendError('not_connected', 'The recorder is not running.');
    }
    return status;
  }

  async function handle<M extends Method>(method: M, params: ParamsOf<M> | undefined): Promise<unknown> {
    await delay(LATENCY_MS);
    const current = requireStatus();
    switch (method) {
      case 'status.get':
        return current;
      case 'stats.get':
        return tickStats();
      case 'settings.get':
        return settings;
      case 'settings.set':
        return settingsMock.set((params as ParamsOf<'settings.set'>).settings);
      case 'hotkey.suspend':
        settingsMock.suspend((params as ParamsOf<'hotkey.suspend'>).suspended);
        return {};
      case 'clip.save': {
        if (current.state !== 'buffering') {
          throw new BackendError('not_buffering', 'The recorder is not recording.');
        }
        await delay(SAVE_MS - LATENCY_MS);
        const game = current.game?.name ?? null;
        const now = new Date();
        const stamp = now.toISOString().slice(0, 19);
        const saved: ClipSaved = {
          path: mockClipPath(game, now),
          clip_id: crypto.randomUUID(),
          duration_s: current.buffer.seconds + 0.6,
          bytes: 76543210,
          game,
          created_utc: `${stamp}Z`,
          save_ms: 180,
        };
        library.saved(saved);
        if (subscribed.includes('clips')) emit('clip.saved', saved);
        return saved;
      }
      case 'buffer.set_paused': {
        const { paused } = params as ParamsOf<'buffer.set_paused'>;
        if (!paused && current.state === 'error') {
          // The mock treats a resume in the error state as a successful retry.
          const recovered = statusFixture('buffering') ?? current;
          setStatus(recovered);
          return status ?? recovered;
        }
        if (paused === (current.state === 'paused')) return current;
        let next: RecorderStatus;
        if (paused) {
          beforePause = current;
          next = {
            ...current,
            state: 'paused',
            paused_reason: 'user',
            buffer: { ...current.buffer, seconds_filled: 0, bytes: 0 },
          };
        } else {
          next = beforePause ?? statusFixture('buffering') ?? current;
          beforePause = null;
        }
        setStatus(next);
        return status ?? next;
      }
      case 'audio.capture_devices':
        return settingsMock.devices();
      case 'audio.render_devices':
        return settingsMock.renderDevices();
      case 'audio.sessions':
        return settingsMock.sessions();
      case 'displays.list':
        return settingsMock.displays();
      case 'encoders.list':
        return settingsMock.encoders();
      case 'sound.preview':
        // The recorder plays it; the mock has no sound.
        console.info('mock: sound.preview', (params as ParamsOf<'sound.preview'>).kind);
        return {};
      case 'daemon.shutdown':
        setTimeout(disconnect, 0);
        return {};
      default:
        throw new BackendError('unknown_method', `Unknown method ${String(method)}.`);
    }
  }

  function connect(next: RecorderStatus): void {
    status = settingsMock.follow(next);
    connection = { connected: true, daemon_version: '0.1.0', profile: 'mock' };
    emit('connection', connection);
    applyTopics(subscribed);
  }

  function disconnect(): void {
    status = null;
    connection = { connected: false };
    emit('connection', connection);
    applyTopics(subscribed);
  }

  // The window controls in the browser preview do nothing but remember a maximized flag, so
  // Maximize switches to Restore and back (ui-spec 4.2).
  let maximized = false;
  const maximizedWatchers = new Set<(maximized: boolean) => void>();

  return {
    kind: 'mock',

    async request<M extends Method>(method: M, params?: ParamsOf<M>): Promise<ResultOf<M>> {
      return (await handle(method, params)) as ResultOf<M>;
    },

    subscribe(list: readonly Topic[]): Unsubscribe {
      return topics.add(list);
    },

    on<E extends BackendEvent>(event: E, handler: (payload: BackendEvents[E]) => void): Unsubscribe {
      let set = handlers.get(event);
      if (!set) {
        set = new Set();
        handlers.set(event, set);
      }
      const h = handler as (payload: never) => void;
      set.add(h);
      return () => {
        set.delete(h);
      };
    },

    async connection(): Promise<ConnectionInfo> {
      await delay(LATENCY_MS);
      return { ...connection };
    },

    async startDaemon(): Promise<void> {
      await delay(LATENCY_MS);
      if (connection.connected) return;
      // Like the real daemon: the pipe appears, the pipeline starts, then buffering begins.
      const starting = statusFixture('starting');
      const buffering = statusFixture('buffering');
      if (!starting || !buffering) return;
      setTimeout(() => connect(starting), 400);
      setTimeout(() => setStatus(buffering), 1400);
    },

    async appInfo(): Promise<AppInfo> {
      return { version: '0.1.0', profile: 'mock', debug: true };
    },

    async launchArgs(): Promise<LaunchArgs> {
      return pickLaunch(search, editorScenario ? editor.launchPath() : null);
    },

    libraryList: () => library.list(),
    libraryThumbnail: (path) => library.thumbnail(path),
    libraryFilmstrip: (path) => (editor.owns(path) ? editor.filmstrip(path) : library.filmstrip(path)),
    async clipRename(path, newName) {
      const entry = await library.rename(path, newName);
      editor.renamed(path, entry.path);
      return entry;
    },
    clipDelete: (paths) => library.remove(paths),
    clipReveal: (path) => library.reveal(path),
    clipRevealMany: () => delay(LATENCY_MS),
    clipCopyToClipboard: (paths) => library.copy(paths),
    libraryOpenFolder: () => library.openFolder(),
    ffmpegStatus: () => (isSettingsMock(search) ? settingsMock.ffmpegStatus() : library.ffmpegStatus()),
    fileUrl: (path) => editor.url(path) ?? mockFileUrl(path),

    clipOpen: (path) => editor.clipOpen(path),
    clipAudio: (path, track) => editor.clipAudio(path, track),
    clipPeaks: (path, track) => editor.clipPeaks(path, track),
    editSave: (clipId, state) => editor.editSave(clipId, state),
    clipSavePlan: (path, trim, crop) => editor.savePlan(path, trim, crop),
    clipSave: (path, trim, crop, asNew) => editor.save(path, trim, crop, asNew, (p) => emit('clip.save-progress', p)),
    uiLog: (level, message) => {
      console[level](`[ui_log] ${message}`);
    },

    exportDefaults: () => exporter.defaults(),
    exportPlans: (args) => exporter.plans(args),
    exportPickFolder: () => exporter.pickFolder(),
    exportStart: (args) => exporter.start(args),
    exportStartBatch: (args) => exporter.startBatch(args),
    exportCancel: (job) => exporter.cancel(job),

    settingsEstimate: (s) => settingsMock.estimate(s),
    hotkeyCheck: (text) => settingsMock.hotkeyCheck(text),
    pickFolder: () => settingsMock.pickFolder(),
    pickFile: () => settingsMock.pickFile(),
    ffmpegRecheck: () => settingsMock.ffmpegRecheck(),
    settingsInfo: () => settingsMock.info(),
    openLogsFolder: () => delay(LATENCY_MS),
    exportOpenFolder: () => delay(LATENCY_MS),
    openNotices: () => delay(LATENCY_MS),

    updateStatus: () => updater.status(),
    updateCheck: () => updater.check(),
    updateInstall: () => updater.install(),
    updateOpenDownloadPage: () => updater.openDownloadPage(),

    windowMinimize: async () => {},
    windowToggleMaximize: async () => {
      maximized = !maximized;
      for (const w of maximizedWatchers) w(maximized);
    },
    windowClose: async () => {},
    windowIsMaximized: async () => maximized,
    watchMaximized(handler: (maximized: boolean) => void): Unsubscribe {
      maximizedWatchers.add(handler);
      handler(maximized);
      return () => {
        maximizedWatchers.delete(handler);
      };
    },
  };
}
