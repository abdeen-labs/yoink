// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// The editor half of the mock backend. `?mock=editor|editor-noffmpeg|editor-silent|editor-long|
// editor-edited|editor-missing|editor-export` opens the editor on a clip whose media are real files
// made by `npm run dev:media` and served by the dev server at /dev-media/. Edit states are kept in
// sessionStorage (so a reload restores them) and every editSave is recorded in
// `window.__yoinkMock.editSaves` for checks from the console. Part of the mock chunk.

import { BackendError } from './backend';
import type { MockLibrary } from './mock-library';
import type {
  ClipEntry,
  ClipOpen,
  Crop,
  EditState,
  EditorTrack,
  FilmstripInfo,
  PeaksDto,
  SavePlan,
  SaveProgress,
  TrackRole,
  Trim,
} from './types';

export const editorScenarios = [
  'editor',
  'editor-noffmpeg',
  'editor-silent',
  'editor-long',
  'editor-edited',
  'editor-missing',
  // The editor with the export panel open (Editor.svelte opens it; mock-export.ts).
  'editor-export',
] as const;
export type EditorScenario = (typeof editorScenarios)[number];

/** Simulated latency of opening a clip and of each FFmpeg product. */
const OPEN_MS = 30;
const AUDIO_MS = 60;
const PEAKS_MS = 120;
const STRIP_MS = 200;
const TRIM_MS = 700;
/** A crop is saved in this many steps of this length. */
const CROP_STEPS = 30;
const CROP_STEP_MS = 100;

const MEDIA = '/dev-media/';
const CLIPS_DIR = 'C:\\Users\\me\\Videos\\Yoink';
const ROLES: TrackRole[] = ['game', 'comms', 'mic'];

/** One clip of .dev-media/manifest.json. */
interface MediaEntry {
  file: string;
  bytes: number;
  duration_s: number;
  fps: number;
  width: number;
  height: number;
  tracks: { name: string; audio: string }[];
  strip: { file: string; tiles: number; tile_width: number; tile_height: number; interval_s: number };
  peaks: string;
}

interface Manifest {
  editor: MediaEntry;
  long: MediaEntry;
}

/** What the mock knows about each clip path it serves. */
interface MockClip {
  media: MediaEntry;
  clipId: string;
  /** All tracks empty. */
  silent: boolean;
  /** The video file does not exist. */
  missing: boolean;
}

export interface MockSave {
  clipId: string;
  state: EditState;
  at: number;
}

declare global {
  interface Window {
    __yoinkMock?: {
      editSaves: MockSave[];
      // Export switches (mock-export.ts).
      exportOutcome?: string;
      pickFolder?: string | null;
      exports?: string[];
      // Settings switches and the subscription log (mock-settings.ts, mock.ts).
      refuse?: boolean;
      hotkeyTaken?: boolean;
      pickFile?: string | null;
      /** The daemon topics subscribed to now. */
      topics?: string[];
      /** Every change of the subscribed topics, oldest first (`stats,status`). */
      topicLog?: string[];
    };
  }
}

const delay = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

function pad(n: number): string {
  return String(n).padStart(2, '0');
}

function storageKey(clipId: string): string {
  return `yoink-mock-edit:${clipId}`;
}

export interface MockEditor {
  /** The path `?mock=<scenario>` opens. */
  launchPath(): string;
  /** URL of a served path, or null when the path is not the editor's. */
  url(path: string): string | null;
  /** True when `path` is one of the editor's clips. */
  owns(path: string): boolean;
  /** Follows a rename made through the mock library. */
  renamed(from: string, to: string): void;
  clipOpen(path: string): Promise<ClipOpen>;
  clipAudio(path: string, track: number): Promise<string | null>;
  clipPeaks(path: string, track: number): Promise<PeaksDto>;
  filmstrip(path: string): Promise<FilmstripInfo>;
  editSave(clipId: string, state: EditState): Promise<EditState>;
  savePlan(path: string, trim: Trim | null, crop: Crop | null): Promise<SavePlan>;
  /** The saved clip plays the same media; only its length, picture size and bytes are new. */
  save(path: string, trim: Trim | null, crop: Crop | null, asNew: boolean, progress: (p: SaveProgress) => void): Promise<ClipEntry>;
}

/** `scenario` null: no clip of its own; library clips open on the 20 s test media. */
export function createMockEditor(scenario: EditorScenario | null, library: MockLibrary): MockEditor {
  const noFfmpeg = scenario === 'editor-noffmpeg';
  const long = scenario === 'editor-long';
  const created = new Date();
  created.setHours(21, 4, 33, 0);
  const game = 'Counter-Strike 2';
  const stamp = `${created.getFullYear()}-${pad(created.getMonth() + 1)}-${pad(created.getDate())} 21-04-33`;
  const startPath = `${CLIPS_DIR}\\${game}\\${game} ${stamp}.mp4`;
  const clipId = `mock-dev-${scenario ?? 'none'}`;
  const clips = new Map<string, MockClip>();
  const saves: MockSave[] = [];
  window.__yoinkMock = { editSaves: saves };

  let manifest: Promise<Manifest> | null = null;
  function loadManifest(): Promise<Manifest> {
    manifest ??= fetch(`${MEDIA}manifest.json`).then(async (r) => {
      if (!r.ok) throw new Error(String(r.status));
      return (await r.json()) as Manifest;
    });
    return manifest.catch(() => {
      manifest = null;
      throw new BackendError('dev_media_missing', 'The editor test media is missing: run npm run dev:media in apps/ui.');
    });
  }

  // The scenario's clip is listed by the library once the manifest is known (so the library
  // shows it when going back to Clips).
  let started = false;
  function registerStart(m: Manifest): void {
    if (scenario === null || started) return;
    started = true;
    const media = long ? m.long : m.editor;
    clips.set(startPath, { media, clipId, silent: scenario === 'editor-silent', missing: scenario === 'editor-missing' });
    library.insert(entryFor(startPath, media, clipId));
  }
  void loadManifest().then(registerStart, () => {});

  if (scenario === 'editor-edited' && sessionStorage.getItem(storageKey(clipId)) === null) {
    const seeded: EditState = {
      version: 1,
      clip_id: clipId,
      trim: { in_s: 4, out_s: 14 },
      crop: { x: 436, y: 0, width: 406, height: 720 },
      tracks: [
        { role: 'game', gain_db: 9, muted: false, solo: false },
        { role: 'comms', gain_db: 0, muted: true, solo: false },
        { role: 'mic', gain_db: 0, muted: false, solo: false },
      ],
    };
    sessionStorage.setItem(storageKey(clipId), JSON.stringify(seeded));
  }

  function entryFor(path: string, media: MediaEntry, id: string): ClipEntry {
    const fileName = path.slice(path.lastIndexOf('\\') + 1);
    return {
      path,
      file_name: fileName,
      clip_id: id,
      title: game,
      game,
      custom_name: false,
      created_ms: created.getTime(),
      duration_s: media.duration_s,
      bytes: media.bytes,
      width: media.width,
      height: media.height,
      fps: media.fps,
      audio_tracks: media.tracks.map((t) => t.name),
      readable: true,
      picture_frozen: false,
      thumb: null,
      strip: null,
    };
  }

  /** The clip of a path; a clip of the mock library plays the 20 s test media. */
  async function find(path: string): Promise<MockClip> {
    const m = await loadManifest();
    registerStart(m);
    let c = clips.get(path);
    if (!c) {
      const listed = library.entry(path);
      if (!listed?.readable) throw new BackendError('not_found', `${path} does not exist.`);
      c = { media: m.editor, clipId: listed.clip_id, silent: false, missing: false };
      clips.set(path, c);
    }
    return c;
  }

  function loadEdit(id: string): EditState {
    const neutral: EditState = {
      version: 1,
      clip_id: id,
      trim: null,
      crop: null,
      tracks: ROLES.map((role) => ({ role, gain_db: 0, muted: false, solo: false })),
    };
    const raw = sessionStorage.getItem(storageKey(id));
    if (!raw) return neutral;
    try {
      return { ...neutral, ...(JSON.parse(raw) as EditState), clip_id: id };
    } catch {
      return neutral;
    }
  }

  const peaksCache = new Map<string, Promise<number[][]>>();
  function peaksOf(media: MediaEntry): Promise<number[][]> {
    let p = peaksCache.get(media.peaks);
    if (!p) {
      p = fetch(MEDIA + media.peaks)
        .then((r) => r.json() as Promise<{ tracks: number[][] }>)
        .then((j) => j.tracks);
      peaksCache.set(media.peaks, p);
    }
    return p;
  }

  function requireFfmpeg(): void {
    if (noFfmpeg) {
      throw new BackendError('ffmpeg_not_found', 'FFmpeg was not found. Set its location in Settings or put ffmpeg.exe on PATH.');
    }
  }

  /** The test media has a full picture every second, like a real clip. */
  async function savePlan(path: string, trim: Trim | null, crop: Crop | null): Promise<SavePlan> {
    const c = await find(path);
    await delay(OPEN_MS);
    const d = c.media.duration_s;
    const start = trim?.in_s ?? 0;
    const in_s = crop ? start : Math.floor(start + 1e-6);
    const out_s = trim && trim.out_s < d - 1e-3 ? trim.out_s : d;
    const { width, height } = crop ?? c.media;
    return { in_s, out_s, duration_s: d, width, height, encodes: crop !== null, changes: crop !== null || in_s > 0 || out_s < d };
  }

  return {
    launchPath: () => startPath,

    url(path) {
      const c = clips.get(path);
      if (!c) return null;
      return `${MEDIA}${c.missing ? 'missing.mp4' : c.media.file}?v=${c.media.bytes}`;
    },

    owns: (path) => clips.has(path) || path === startPath,

    renamed(from, to) {
      const c = clips.get(from);
      if (!c) return;
      clips.delete(from);
      clips.set(to, c);
    },

    async clipOpen(path) {
      const c = await find(path);
      await delay(OPEN_MS);
      const entry = library.entry(path) ?? entryFor(path, c.media, c.clipId);
      const tracks: EditorTrack[] = c.media.tracks.map((t, i) => ({
        index: i,
        role: ROLES[i] ?? 'other',
        name: t.name,
        channels: 2,
        sample_rate: 48000,
        empty: c.silent,
      }));
      return {
        clip: entry,
        in_library: true,
        can_save: true,
        duration_s: c.media.duration_s,
        fps: c.media.fps,
        width: c.media.width,
        height: c.media.height,
        video_codec: 'H.264',
        tracks,
        edit: loadEdit(c.clipId),
        ffmpeg: !noFfmpeg,
      };
    },

    async clipAudio(path, track) {
      const c = await find(path);
      const t = c.media.tracks[track];
      if (!t) throw new BackendError('invalid_request', `The clip has no audio track ${track}.`);
      if (c.silent) return null;
      requireFfmpeg();
      await delay(AUDIO_MS);
      return `${MEDIA}${t.audio}?v=${c.media.bytes}`;
    },

    async clipPeaks(path, track) {
      const c = await find(path);
      if (!c.media.tracks[track]) throw new BackendError('invalid_request', `The clip has no audio track ${track}.`);
      if (c.silent) return { per_second: 100, values: [] };
      requireFfmpeg();
      await delay(PEAKS_MS);
      const all = await peaksOf(c.media);
      return { per_second: 100, values: all[track] ?? [] };
    },

    async filmstrip(path) {
      const c = await find(path);
      requireFfmpeg();
      await delay(STRIP_MS);
      return { ...c.media.strip, path: `${MEDIA}${c.media.strip.file}` };
    },

    async editSave(id, state) {
      await delay(OPEN_MS);
      const stored: EditState = { ...state, clip_id: id };
      const untouched = stored.trim === null && stored.crop === null && stored.tracks.every((t) => t.gain_db === 0 && !t.muted && !t.solo);
      if (untouched) sessionStorage.removeItem(storageKey(id));
      else sessionStorage.setItem(storageKey(id), JSON.stringify(stored));
      saves.push({ clipId: id, state: structuredClone(stored), at: performance.now() });
      return stored;
    },

    savePlan,

    async save(path, trim, crop, asNew, progress) {
      const c = await find(path);
      const plan = await savePlan(path, trim, crop);
      if (plan.encodes) {
        for (let i = 0; i <= CROP_STEPS; i++) {
          progress({ job: 0, fraction: i / CROP_STEPS });
          await delay(CROP_STEP_MS);
        }
      } else await delay(TRIM_MS);
      const length = plan.out_s - plan.in_s;
      const media = { ...c.media, duration_s: length, width: plan.width, height: plan.height, bytes: Math.round((c.media.bytes * length) / c.media.duration_s) };
      const old = library.entry(path) ?? entryFor(path, c.media, c.clipId);
      const id = asNew ? crypto.randomUUID() : c.clipId;
      const to = asNew ? path.replace(/( \(\d+\))?\.mp4$/i, ` (${clips.size + 1}).mp4`) : path;
      const entry: ClipEntry = {
        ...old,
        path: to,
        file_name: to.slice(to.lastIndexOf('\\') + 1),
        clip_id: id,
        duration_s: media.duration_s,
        bytes: media.bytes,
        width: media.width,
        height: media.height,
      };
      const edit = { ...loadEdit(c.clipId), clip_id: id, trim: null, crop: null };
      sessionStorage.setItem(storageKey(id), JSON.stringify(edit));
      clips.set(to, { ...c, media, clipId: id });
      if (asNew) library.insert(entry);
      else library.replace(entry);
      return entry;
    },
  };
}
