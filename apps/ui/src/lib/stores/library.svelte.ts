// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// The clip library (ui-spec 5): the last listing, filter, search, selection and the images made
// so far. Module state, so it survives a trip to the editor and back.

import { SvelteSet } from 'svelte/reactivity';
import { backend, BackendError, type ClipEntry, type FilmstripInfo, type LibraryListing } from '../api';

/** Rescans caused by the window coming back are at most this often (ms, a rate, not a style). */
const FOCUS_REFRESH_MIN_MS = 1000;

export type GameFilter = 'all' | 'desktop' | `game:${string}`;

/** Codes that mean no image can be made at all, so none is asked for again. */
const FFMPEG_MISSING = new Set(['ffmpeg_not_found', 'ffmpeg_unusable']);

class Library {
  /** The last listing; null until the first scan answers. */
  listing: LibraryListing | null = $state.raw(null);
  /** The last scan failed as a whole (not the folder states, which are in the listing). */
  error: string | null = $state(null);
  game: GameFilter = $state('all');
  query = $state('');
  /** Selected clip paths. */
  readonly selected = new SvelteSet<string>();
  /** The clip that holds the roving tab stop. */
  focus: string | null = $state(null);
  /**
   * Thumbnail URLs by clip path. Filled lazily as cells come near the viewport, also for
   * thumbnails the listing reports as cached, so 1,000 clips do not load 1,000 images at once.
   */
  thumbs: Record<string, string> = $state({});
  /** Cached thumbnail files the last listing reported, by clip path. */
  private thumbFiles = new Map<string, string>();
  /** Filmstrips by clip path. */
  strips: Record<string, FilmstripInfo> = $state({});
  /** FFmpeg cannot be used: no thumbnails or filmstrips are asked for. */
  ffmpegMissing = $state(false);
  /** Scroll position of the grid, restored when the view comes back. */
  scrollTop = 0;

  private running: Promise<void> | null = null;
  private again = false;
  private lastRefresh = 0;

  /** All clips, newest first. */
  get clips(): ClipEntry[] {
    return this.listing?.clips ?? [];
  }

  /** Rescans; a call while a scan runs schedules one more scan after it. */
  refresh(): Promise<void> {
    if (this.running) {
      this.again = true;
      return this.running;
    }
    this.lastRefresh = performance.now();
    this.running = (async () => {
      try {
        do {
          this.again = false;
          await this.scan();
        } while (this.again);
      } finally {
        this.running = null;
      }
    })();
    return this.running;
  }

  /** Rescans when the window comes back, at most once a second. */
  refreshSoon(): void {
    if (performance.now() - this.lastRefresh < FOCUS_REFRESH_MIN_MS) return;
    void this.refresh();
  }

  private async scan(): Promise<void> {
    let listing: LibraryListing;
    try {
      listing = await backend.libraryList();
    } catch (e) {
      this.error = BackendError.from(e).message;
      return;
    }
    this.error = null;
    const thumbs: Record<string, string> = {};
    const strips: Record<string, FilmstripInfo> = {};
    this.thumbFiles.clear();
    // The images of a clip whose file changed (a saved trim) are made again.
    const sizes = new Map(this.clips.map((c) => [c.path, c.bytes]));
    for (const c of listing.clips) {
      const same = (sizes.get(c.path) ?? c.bytes) === c.bytes;
      const known = same ? this.thumbs[c.path] : undefined;
      if (known) thumbs[c.path] = known;
      if (c.thumb) this.thumbFiles.set(c.path, c.thumb);
      const strip = c.strip ?? (same ? this.strips[c.path] : undefined);
      if (strip) strips[c.path] = strip;
    }
    this.thumbs = thumbs;
    this.strips = strips;
    this.listing = listing;
    // The selection survives a rescan by path.
    const present = new Set(listing.clips.map((c) => c.path));
    for (const p of [...this.selected]) if (!present.has(p)) this.selected.delete(p);
    if (this.focus && !present.has(this.focus)) this.focus = null;
    // A game filter whose clips are all gone falls back to all games.
    if (this.game !== 'all' && !listing.clips.some((c) => matchesGame(c, this.game))) this.game = 'all';
  }

  /** Makes (or finds) the thumbnail of a clip. */
  async loadThumb(path: string): Promise<void> {
    if (this.thumbs[path]) return;
    const cached = this.thumbFiles.get(path);
    if (cached) {
      this.thumbs[path] = backend.fileUrl(cached);
      return;
    }
    if (this.ffmpegMissing) return;
    try {
      const file = await backend.libraryThumbnail(path);
      this.thumbs[path] = backend.fileUrl(file);
    } catch (e) {
      this.noteImageError(e, path);
    }
  }

  /** Makes (or finds) the filmstrip of a clip. */
  async loadStrip(path: string): Promise<void> {
    if (this.ffmpegMissing || this.strips[path]) return;
    try {
      this.strips[path] = await backend.libraryFilmstrip(path);
    } catch (e) {
      this.noteImageError(e, path);
    }
  }

  private noteImageError(e: unknown, path: string): void {
    const err = BackendError.from(e);
    if (FFMPEG_MISSING.has(err.code)) this.ffmpegMissing = true;
    else console.warn(`image for ${path} failed: ${err.code}: ${err.message}`);
  }

  /** Asks the backend once whether FFmpeg can be used. */
  async checkFfmpeg(): Promise<void> {
    try {
      const s = await backend.ffmpegStatus();
      this.ffmpegMissing = !s.found;
    } catch (e) {
      console.warn('ffmpeg_status failed', e);
    }
  }

  /** Renames a clip; the selection and images follow the new path. Throws a BackendError. */
  async rename(path: string, newName: string): Promise<ClipEntry> {
    const entry = await backend.clipRename(path, newName);
    if (entry.path !== path) {
      const wasSelected = this.selected.delete(path);
      if (wasSelected) this.selected.add(entry.path);
      if (this.focus === path) this.focus = entry.path;
      // Cache files are named by clip id, size and time, which a rename keeps.
      const thumb = this.thumbs[path];
      if (thumb && !entry.thumb) this.thumbs[entry.path] = thumb;
      const strip = this.strips[path];
      if (strip && !entry.strip) this.strips[entry.path] = strip;
    }
    if (this.listing) {
      // Show the new name at once; the rescan below confirms it.
      this.listing = {
        ...this.listing,
        clips: this.listing.clips.map((c) => (c.path === path ? entry : c)),
      };
      if (entry.thumb) this.thumbFiles.set(entry.path, entry.thumb);
    }
    void this.refresh();
    return entry;
  }

  /** A clip's file was replaced (a saved trim): its images are of the old one. */
  replaced(entry: ClipEntry): void {
    delete this.thumbs[entry.path];
    delete this.strips[entry.path];
    this.thumbFiles.delete(entry.path);
    if (this.listing) {
      this.listing = {
        ...this.listing,
        clips: this.listing.clips.map((c) => (c.path === entry.path ? entry : c)),
      };
    }
    void this.refresh();
  }

  /** Moves clips to the Recycle Bin; returns the number that could not be. */
  async remove(paths: string[]): Promise<{ deleted: string[]; failed: number }> {
    let deleted: string[] = [];
    let failed = paths.length;
    try {
      const r = await backend.clipDelete(paths);
      deleted = r.deleted;
      failed = r.failed.length;
      for (const f of r.failed) console.warn(`not deleted: ${f.path}: ${f.message}`);
    } catch (e) {
      console.warn('clip_delete failed', e);
    }
    for (const p of deleted) this.selected.delete(p);
    await this.refresh();
    return { deleted, failed };
  }
}

/** Whether a clip belongs to a game filter. Unreadable files only show under all games. */
export function matchesGame(c: ClipEntry, game: GameFilter): boolean {
  if (game === 'all') return true;
  if (!c.readable) return false;
  if (game === 'desktop') return c.game === null;
  return c.game === game.slice('game:'.length);
}

/** Whether a clip matches an already trimmed, lower-cased query string. */
export function matchesNormalizedQuery(c: ClipEntry, q: string): boolean {
  if (q === '') return true;
  return (
    c.title.toLowerCase().includes(q) ||
    c.file_name.toLowerCase().includes(q) ||
    (c.game !== null && c.game.toLowerCase().includes(q))
  );
}

/** Whether a clip matches the search text (title, file name or game, any letter case). */
export function matchesQuery(c: ClipEntry, query: string): boolean {
  return matchesNormalizedQuery(c, query.trim().toLowerCase());
}

export const library = new Library();
