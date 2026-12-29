// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// The library half of the mock backend: clip fixtures for every library state, and thumbnails
// and filmstrips drawn at run time on a canvas as flat rectangles in the colors of the design
// tokens (development only: no image files, no gradients). Part of the mock chunk.

import { BackendError } from './backend';
import type { ClipEntry, ClipSaved, DeleteResult, FfmpegStatus, FilmstripInfo, LibraryListing } from './types';

export const libraryScenarios = [
  'library',
  'library-1000',
  'library-empty',
  'library-missing',
  'library-unreadable',
  'library-noffmpeg',
] as const;
export type LibraryScenario = (typeof libraryScenarios)[number];

/** Simulated time FFmpeg takes for one image. */
const THUMB_MS = 90;
const STRIP_MS = 160;
const LIST_MS = 40;
/** At most this many simulated FFmpeg jobs at once, like the backend. */
const MAX_JOBS = 2;
const STRIP_TILE_W = 128;
const STRIP_TILE_H = 72;
const STRIP_MAX_TILES = 30;
const THUMB_W = 480;
const THUMB_H = 270;

const DEFAULT_DIR = 'C:\\Users\\me\\Videos\\Yoink';

const GAMES = [
  'Counter-Strike 2',
  'Valorant',
  'Rocket League',
  'Apex Legends',
  "Baldur's Gate 3",
  'The Elder Scrolls V: Skyrim Special Edition, Anniversary Upgrade with all Creation Club content',
];

/** Small deterministic random numbers, so fixtures are the same on every load. */
function rng(seed: number): () => number {
  let s = seed >>> 0 || 1;
  return () => {
    s ^= s << 13;
    s ^= s >>> 17;
    s ^= s << 5;
    return (s >>> 0) / 4294967296;
  };
}

function pad(n: number): string {
  return String(n).padStart(2, '0');
}

/** `YYYY-MM-DD HH-MM-SS` in local time, as the daemon names files. */
function stamp(d: Date): string {
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}-${pad(d.getMinutes())}-${pad(d.getSeconds())}`;
}

/** The daemon's generated-name shape (src-tauri library/names.rs). */
const GENERATED = /^.*\S.* \d{4}-\d{2}-\d{2} \d{2}-\d{2}-\d{2}( \(\d+\))?$/;

function folderOf(path: string): string {
  return path.slice(0, path.lastIndexOf('\\'));
}

function stemOf(fileName: string): string {
  const dot = fileName.lastIndexOf('.');
  return dot > 0 ? fileName.slice(0, dot) : fileName;
}

function titleFor(stem: string, game: string | null): [string, boolean] {
  if (GENERATED.test(stem)) return [game?.trim() || 'Desktop', false];
  return [stem, true];
}

let idCounter = 0;

function makeClip(
  dir: string,
  game: string | null,
  created: Date,
  duration: number,
  opts: { name?: string; frozen?: boolean } = {},
): ClipEntry {
  const folder = game ?? 'Desktop';
  const stem = opts.name ?? `${folder} ${stamp(created)}`;
  const fileName = `${stem}.mp4`;
  const [title, custom] = titleFor(stem, game);
  const bytes = Math.round(duration * 2_550_000 * (0.85 + (idCounter % 7) * 0.05));
  idCounter += 1;
  return {
    path: `${dir}\\${folder.replace(/[<>:"/\\|?*]/g, ' ')}\\${fileName}`,
    file_name: fileName,
    clip_id: `mock-${idCounter.toString(16).padStart(8, '0')}`,
    title,
    game,
    custom_name: custom,
    created_ms: created.getTime(),
    duration_s: duration,
    bytes,
    width: 1920,
    height: 1080,
    fps: 60,
    audio_tracks: ['Game', 'Comms', 'Mic'],
    readable: true,
    picture_frozen: opts.frozen ?? false,
    thumb: null,
    strip: null,
  };
}

function unreadable(dir: string, name: string, created: Date): ClipEntry {
  idCounter += 1;
  return {
    path: `${dir}\\${name}`,
    file_name: name,
    clip_id: `h${idCounter.toString(16).padStart(16, '0')}`,
    title: name,
    game: null,
    custom_name: !GENERATED.test(stemOf(name)),
    created_ms: created.getTime(),
    duration_s: 0,
    bytes: 1_048_576,
    width: 0,
    height: 0,
    fps: 0,
    audio_tracks: [],
    readable: false,
    picture_frozen: false,
    thumb: null,
    strip: null,
  };
}

/** About 40 clips over several days and games: custom-named, no game, unreadable, long title. */
function regularFixture(dir: string, now: Date): ClipEntry[] {
  const r = rng(7);
  const clips: ClipEntry[] = [];
  // Days ago and how many clips; the last entries fall into the previous year.
  const days = [0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 2, 2, 2, 4, 4, 4, 4, 6, 6, 9, 9, 9, 12, 12, 15, 20, 20, 27, 27, 33, 40, 41];
  days.forEach((ago, i) => {
    const d = new Date(now);
    d.setDate(d.getDate() - ago);
    d.setHours(ago === 0 ? Math.max(0, now.getHours() - 1 - i) : 23 - ((i * 3) % 14), Math.floor(r() * 60), Math.floor(r() * 60));
    const game = i % 9 === 4 ? null : (GAMES[Math.floor(r() * (GAMES.length - 1))] ?? null);
    clips.push(makeClip(dir, game, d, i % 11 === 3 ? 120.4 : i % 5 === 2 ? 60.6 : 30.6));
  });
  const lastYear = new Date(now.getFullYear() - 1, 11, 14, 21, 4, 33);
  clips.push(makeClip(dir, 'Counter-Strike 2', lastYear, 30.6));
  clips.push(makeClip(dir, 'Rocket League', new Date(lastYear.getTime() - 3600_000), 15.2));
  // A long title, a custom name (with and without a game), a long clip and an unreadable file.
  const t = (h: number, m: number, ago = 0) => {
    const d = new Date(now);
    d.setDate(d.getDate() - ago);
    d.setHours(h, m, 12);
    return d;
  };
  clips.push(makeClip(dir, GAMES[5] ?? null, t(Math.max(0, now.getHours() - 2), 41), 30.6));
  clips.push(makeClip(dir, 'Counter-Strike 2', t(20, 15, 1), 30.6, { name: 'Ace on Mirage' }));
  clips.push(makeClip(dir, null, t(18, 2, 2), 45.3, { name: 'Bug repro for the devs' }));
  clips.push(makeClip(dir, 'Valorant', t(22, 30, 4), 3723.2));
  // A clip whose picture froze while a game had the screen to itself (D-59).
  clips.push(makeClip(dir, 'Geometry Dash', t(19, 20, 1), 30.6, { frozen: true }));
  clips.push(unreadable(dir, 'broken recording.mp4', t(17, 45, 1)));
  return clips;
}

/** 1,000 clips over about four months. */
function largeFixture(dir: string, now: Date): ClipEntry[] {
  const r = rng(1000);
  const clips: ClipEntry[] = [];
  let t = now.getTime() - 20 * 60_000;
  for (let i = 0; i < 1000; i++) {
    t -= Math.floor(r() * 3 * 3600_000 + 10 * 60_000);
    const game = r() < 0.12 ? null : (GAMES[Math.floor(r() * (GAMES.length - 1))] ?? null);
    clips.push(makeClip(dir, game, new Date(t), r() < 0.2 ? 60.6 : 30.6));
  }
  return clips;
}

function sortNewest(clips: ClipEntry[]): void {
  clips.sort((a, b) => b.created_ms - a.created_ms || (a.path < b.path ? -1 : 1));
}

// ---------------------------------------------------------------------------------------------
// Images

const PALETTE = ['--track-game', '--track-comms', '--track-mic', '--ok', '--warn', '--err', '--fg-1', '--fg-2'] as const;
const BACKGROUNDS = ['--bg-3', '--bg-4', '--line-2', '--fg-3'] as const;

function token(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

function hash(s: string): number {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

/** One frame: a flat background, a ground band and two blocks; `t` (0..1) moves the blocks. */
function drawFrame(ctx: CanvasRenderingContext2D, x: number, w: number, h: number, seed: number, t: number): void {
  const r = rng(seed);
  const bg = BACKGROUNDS[Math.floor(r() * BACKGROUNDS.length)] ?? '--bg-3';
  const a = PALETTE[Math.floor(r() * PALETTE.length)] ?? '--fg-1';
  const b = PALETTE[Math.floor(r() * PALETTE.length)] ?? '--fg-2';
  ctx.fillStyle = token(bg);
  ctx.fillRect(x, 0, w, h);
  ctx.fillStyle = token('--bg-2');
  ctx.fillRect(x, h * (0.62 + r() * 0.1), w, h);
  ctx.fillStyle = token(a);
  const bw = w * (0.16 + r() * 0.12);
  ctx.fillRect(x + (w - bw) * ((r() + t) % 1), h * (0.2 + r() * 0.25), bw, h * (0.3 + r() * 0.2));
  ctx.fillStyle = token(b);
  const cw = w * 0.1;
  ctx.fillRect(x + (w - cw) * ((r() + t * 1.7) % 1), h * 0.66, cw, h * 0.12);
}

const imageCache = new Map<string, string>();

function thumbDataUrl(id: string): string {
  const canvas = document.createElement('canvas');
  canvas.width = THUMB_W;
  canvas.height = THUMB_H;
  const ctx = canvas.getContext('2d');
  if (ctx) drawFrame(ctx, 0, THUMB_W, THUMB_H, hash(id), 0.2);
  return canvas.toDataURL('image/jpeg', 0.85);
}

function stripDataUrl(id: string, tiles: number): string {
  const canvas = document.createElement('canvas');
  canvas.width = STRIP_TILE_W * tiles;
  canvas.height = STRIP_TILE_H;
  const ctx = canvas.getContext('2d');
  if (ctx) {
    for (let i = 0; i < tiles; i++) drawFrame(ctx, i * STRIP_TILE_W, STRIP_TILE_W, STRIP_TILE_H, hash(id), i / tiles);
  }
  return canvas.toDataURL('image/jpeg', 0.85);
}

/** `mock-thumb:<id>` and `mock-strip:<id>:<tiles>` paths become data URLs; others pass through. */
export function mockFileUrl(path: string): string {
  const hit = imageCache.get(path);
  if (hit) return hit;
  let url = path;
  if (path.startsWith('mock-thumb:')) url = thumbDataUrl(path.slice('mock-thumb:'.length));
  else if (path.startsWith('mock-strip:')) {
    const [, id = '', tiles = '1'] = path.split(':');
    url = stripDataUrl(id, Number(tiles));
  } else return path;
  imageCache.set(path, url);
  return url;
}

function stripFor(c: ClipEntry): FilmstripInfo {
  const tiles = Math.max(1, Math.min(STRIP_MAX_TILES, Math.ceil(c.duration_s)));
  return {
    path: `mock-strip:${c.clip_id}:${tiles}`,
    tiles,
    tile_width: STRIP_TILE_W,
    tile_height: STRIP_TILE_H,
    interval_s: c.duration_s / tiles,
  };
}

// ---------------------------------------------------------------------------------------------
// The mock library

const delay = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

export interface MockLibrary {
  list(): Promise<LibraryListing>;
  thumbnail(path: string): Promise<string>;
  filmstrip(path: string): Promise<FilmstripInfo>;
  rename(path: string, newName: string): Promise<ClipEntry>;
  remove(paths: string[]): Promise<DeleteResult>;
  reveal(path: string): Promise<void>;
  copy(paths: string[]): Promise<void>;
  openFolder(): Promise<void>;
  ffmpegStatus(): Promise<FfmpegStatus>;
  /** Adds a clip the mock recorder just saved. */
  saved(clip: ClipSaved): void;
  /** Adds a ready-made entry (the mock editor's clip). */
  insert(clip: ClipEntry): void;
  /** Puts an entry in place of the one with its path (a saved trim). */
  replace(clip: ClipEntry): void;
  /** The current entry of a path, if listed. */
  entry(path: string): ClipEntry | null;
}

export function createMockLibrary(scenario: LibraryScenario | null): MockLibrary {
  const now = new Date();
  let dir = DEFAULT_DIR;
  let state: LibraryListing['state'] = 'ok';
  let defaultDir = true;
  let error: string | null = null;
  let clips: ClipEntry[] = [];
  const noFfmpeg = scenario === 'library-noffmpeg';

  switch (scenario) {
    case 'library':
      clips = regularFixture(dir, now);
      // Some images are already cached from an earlier session.
      clips.forEach((c, i) => {
        if (!c.readable) return;
        if (i % 3 !== 1) c.thumb = `mock-thumb:${c.clip_id}`;
        if (i % 4 === 0) c.strip = stripFor(c);
      });
      break;
    case 'library-1000':
      clips = largeFixture(dir, now);
      clips.forEach((c, i) => {
        if (i % 5 !== 4) c.thumb = `mock-thumb:${c.clip_id}`;
      });
      break;
    case 'library-noffmpeg':
      clips = regularFixture(dir, now);
      break;
    case 'library-empty':
      // The default folder does not exist until the first save: not an error.
      state = 'missing';
      break;
    case 'library-missing':
      dir = 'D:\\Clips';
      state = 'missing';
      defaultDir = false;
      break;
    case 'library-unreadable':
      dir = 'D:\\Clips';
      state = 'unreadable';
      defaultDir = false;
      error = 'Access is denied. (os error 5)';
      break;
    default:
      // Recorder scenarios: an empty library, so the empty state shows each recorder state.
      break;
  }
  sortNewest(clips);

  let running = 0;
  const waiting: (() => void)[] = [];
  async function job<T>(ms: number, f: () => T): Promise<T> {
    if (running >= MAX_JOBS) await new Promise<void>((resolve) => waiting.push(resolve));
    running += 1;
    try {
      await delay(ms);
      return f();
    } finally {
      running -= 1;
      waiting.shift()?.();
    }
  }

  function find(path: string): ClipEntry {
    const c = clips.find((x) => x.path === path);
    if (!c) throw new BackendError('not_found', `${path} does not exist.`);
    return c;
  }

  function requireFfmpeg(): void {
    if (noFfmpeg) {
      throw new BackendError('ffmpeg_not_found', 'FFmpeg was not found. Set its location in Settings or put ffmpeg.exe on PATH.');
    }
  }

  return {
    async list() {
      await delay(LIST_MS);
      return {
        dir,
        state,
        default_dir: defaultDir,
        error,
        clips: clips.map((c) => ({ ...c })),
        total_bytes: clips.reduce((n, c) => n + c.bytes, 0),
      };
    },

    async thumbnail(path) {
      const c = find(path);
      if (c.thumb) return c.thumb;
      if (!c.readable) throw new BackendError('invalid_path', `${path} cannot be read as a clip.`);
      requireFfmpeg();
      return job(THUMB_MS, () => {
        c.thumb = `mock-thumb:${c.clip_id}`;
        return c.thumb;
      });
    },

    async filmstrip(path) {
      const c = find(path);
      if (c.strip) return c.strip;
      if (!c.readable) throw new BackendError('invalid_path', `${path} cannot be read as a clip.`);
      requireFfmpeg();
      return job(STRIP_MS, () => {
        c.strip = stripFor(c);
        return c.strip;
      });
    },

    async rename(path, newName) {
      await delay(LIST_MS);
      const c = find(path);
      const name = newName.trim().replace(/[<>:"/\\|?*\p{Cc}]/gu, ' ').replace(/\s+/g, ' ').trim().replace(/[. ]+$/, '');
      if (name === '') throw new BackendError('invalid_name', 'Enter a name.');
      const ext = c.file_name.slice(c.file_name.lastIndexOf('.'));
      const fileName = `${name}${ext}`;
      const next = `${folderOf(c.path)}\\${fileName}`;
      if (next !== c.path && clips.some((x) => x !== c && x.path.toLowerCase() === next.toLowerCase())) {
        throw new BackendError('name_taken', 'A clip with this name already exists.');
      }
      c.path = next;
      c.file_name = fileName;
      if (c.readable) [c.title, c.custom_name] = titleFor(name, c.game);
      else {
        c.title = fileName;
        c.custom_name = !GENERATED.test(name);
      }
      return { ...c };
    },

    async remove(paths) {
      await delay(LIST_MS);
      const result: DeleteResult = { deleted: [], failed: [] };
      for (const p of paths) {
        const c = clips.find((x) => x.path === p);
        if (!c) result.failed.push({ path: p, message: `${p} does not exist.` });
        else if (!c.readable) result.failed.push({ path: p, message: 'Not deleted: the file is in use by another program.' });
        else {
          clips = clips.filter((x) => x !== c);
          result.deleted.push(p);
        }
      }
      return result;
    },

    async reveal(path) {
      await delay(LIST_MS);
      find(path);
    },

    async copy(paths) {
      await delay(LIST_MS);
      paths.forEach(find);
    },

    async openFolder() {
      await delay(LIST_MS);
      if (state === 'missing') throw new BackendError('missing', `${dir} does not exist.`);
    },

    async ffmpegStatus() {
      await delay(LIST_MS);
      if (noFfmpeg) {
        return {
          found: false,
          path: null,
          version: null,
          source: null,
          encoders: [],
          error: 'FFmpeg was not found. Set its location in Settings or put ffmpeg.exe on PATH.',
        };
      }
      return {
        found: true,
        path: 'C:\\ffmpeg\\bin\\ffmpeg.exe',
        version: '9.1-full_build-www.gyan.dev',
        source: 'path',
        encoders: ['libx264', 'h264_nvenc'],
        error: null,
      };
    },

    saved(clip) {
      if (state === 'unreadable' || (state === 'missing' && !defaultDir)) return;
      state = 'ok';
      const fileName = clip.path.slice(clip.path.lastIndexOf('\\') + 1);
      const [title, custom] = titleFor(stemOf(fileName), clip.game);
      idCounter += 1;
      clips.unshift({
        path: clip.path,
        file_name: fileName,
        clip_id: clip.clip_id,
        title,
        game: clip.game,
        custom_name: custom,
        created_ms: Date.parse(clip.created_utc),
        duration_s: clip.duration_s,
        bytes: clip.bytes,
        width: 1920,
        height: 1080,
        fps: 60,
        audio_tracks: ['Game', 'Comms', 'Mic'],
        readable: true,
        picture_frozen: false,
        thumb: null,
        strip: null,
      });
    },

    insert(clip) {
      state = 'ok';
      clips.unshift({ ...clip });
      sortNewest(clips);
    },

    replace(clip) {
      clips = clips.map((c) => (c.path === clip.path ? { ...clip } : c));
    },

    entry(path) {
      const c = clips.find((x) => x.path === path);
      return c ? { ...c } : null;
    },
  };
}

/** The path the daemon would give a clip saved now (mock `clip.save`). */
export function mockClipPath(game: string | null, at: Date): string {
  const folder = (game ?? 'Desktop').replace(/[<>:"/\\|?*]/g, ' ');
  return `${DEFAULT_DIR}\\${folder}\\${folder} ${stamp(at)}.mp4`;
}
