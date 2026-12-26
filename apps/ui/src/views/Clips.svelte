<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The clip library (ui-spec 5): toolbar, the grid grouped by day, selection, keyboard, rename,
  delete, the context menu and the empty, no-results, folder and FFmpeg states, and with clips
  selected the selection bar and its actions (5.5), exporting and sharing (5.6) among them. The
  data lives in lib/stores/library.svelte.ts and lib/stores/batch-export.svelte.ts; each cell is
  views/clips/ClipCell.svelte.
-->
<script lang="ts">
  import '../styles/tokens-clips.css';
  import { onMount, tick } from 'svelte';
  import { backend, BackendError, type ClipEntry } from '../lib/api';
  import { formatBytes, formatCount, formatDayHeader } from '../lib/format';
  import { batchExport, shareSource } from '../lib/stores/batch-export.svelte';
  import { cards } from '../lib/stores/cards.svelte';
  import { library, matchesGame, matchesNormalizedQuery, type GameFilter } from '../lib/stores/library.svelte';
  import { nav } from '../lib/stores/nav.svelte';
  import { recorder } from '../lib/stores/recorder.svelte';
  import Buddy from '../lib/ui/Buddy.svelte';
  import Button from '../lib/ui/Button.svelte';
  import type { Anchor, Placement } from '../lib/ui/floating';
  import InlineStatus, { type StatusMessage } from '../lib/ui/InlineStatus.svelte';
  import Keys from '../lib/ui/Keys.svelte';
  import Menu from '../lib/ui/Menu.svelte';
  import NoticeBar from '../lib/ui/NoticeBar.svelte';
  import Popover from '../lib/ui/Popover.svelte';
  import Select from '../lib/ui/Select.svelte';
  import TextField from '../lib/ui/TextField.svelte';
  import { dropSecondClick } from '../lib/ui/second-click';
  import { tokenPx } from '../lib/ui/tokens';
  import type { MenuEntry, Option } from '../lib/ui/types';
  import BatchExportForm from './clips/BatchExportForm.svelte';
  import { barOut } from './clips/bar-out';
  import ClipCell from './clips/ClipCell.svelte';
  import DayHeader from './clips/DayHeader.svelte';
  import { overlaps } from './clips/marquee-box';
  import { Marquee } from './clips/marquee.svelte';
  import SelectionBar from './clips/SelectionBar.svelte';
  import { ThumbLoader } from './clips/thumb-loader';

  // ---------------------------------------------------------------------------------------------
  // Data

  const listing = $derived(library.listing);
  const all = $derived(library.clips);

  const gameOptions = $derived.by((): Option<GameFilter>[] => {
    const counts = new Map<string, number>();
    let desktop = 0;
    for (const c of all) {
      if (!c.readable) continue;
      if (c.game === null) desktop += 1;
      else counts.set(c.game, (counts.get(c.game) ?? 0) + 1);
    }
    const games = [...counts.keys()].sort((a, b) => a.localeCompare(b, 'en', { sensitivity: 'base' }));
    const options: Option<GameFilter>[] = [{ value: 'all', label: 'All games' }];
    for (const g of games) options.push({ value: `game:${g}`, label: `${g} (${counts.get(g) ?? 0})` });
    if (desktop > 0) options.push({ value: 'desktop', label: `Desktop (${desktop})` });
    return options;
  });

  /** The clips shown, newest first. Query normalization is hoisted outside the per-clip loop. */
  const shown = $derived.by(() => {
    const game = library.game;
    const q = library.query.trim().toLowerCase();
    if (game === 'all' && q === '') return all;
    return all.filter((c) => matchesGame(c, game) && matchesNormalizedQuery(c, q));
  });
  const indexOf = $derived(new Map(shown.map((c, i) => [c.path, i])));

  interface Group {
    day: number;
    label: string;
    clips: ClipEntry[];
  }

  const groups = $derived.by((): Group[] => {
    const now = Date.now();
    const out: Group[] = [];
    let curDay = Number.NaN;
    let curDayEnd = Number.NaN;
    let curGroup: Group | null = null;
    for (const c of shown) {
      const ms = c.created_ms;
      if (curGroup && ms >= curDay && ms < curDayEnd) {
        curGroup.clips.push(c);
        continue;
      }
      const d = new Date(ms);
      const day = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
      curDayEnd = new Date(d.getFullYear(), d.getMonth(), d.getDate() + 1).getTime();
      curDay = day;
      if (!curGroup || curGroup.day !== day) {
        curGroup = { day, label: formatDayHeader(day, now), clips: [] };
        out.push(curGroup);
      }
      curGroup.clips.push(c);
    }
    return out;
  });

  /** The selection in grid order (only clips that are shown); every action works on this. */
  const selection = $derived(shown.filter((c) => library.selected.has(c.path)));
  const selectionBytes = $derived(selection.reduce((n, c) => n + c.bytes, 0));
  /** Some clip is selected: the checks show on every clip and the selection bar appears. */
  const selecting = $derived(selection.length > 0);
  const barShown = $derived(selecting || batchExport.phase !== 'idle');

  const tabStopPath = $derived(
    library.focus !== null && indexOf.has(library.focus) ? library.focus : (shown[0]?.path ?? null),
  );

  // ---------------------------------------------------------------------------------------------
  // Page states (5.4)

  const folderNotice = $derived.by(() => {
    if (!listing) return null;
    if (listing.state === 'unreadable') return { tone: 'err' as const, text: `The clips folder ${listing.dir} cannot be read.` };
    if (listing.state === 'missing' && !listing.default_dir) {
      return { tone: 'warn' as const, text: `The clips folder ${listing.dir} does not exist.` };
    }
    return null;
  });

  const page = $derived.by(() => {
    if (!listing) return 'loading';
    if (folderNotice) return 'folder';
    if (all.length === 0) return 'empty';
    if (shown.length === 0) return 'noresults';
    return 'grid';
  });

  const hotkey = $derived(recorder.status?.hotkey.combo || 'Alt+S');
  const seconds = $derived(recorder.status?.buffer.seconds ?? 30);
  const lengthText = $derived(seconds % 60 === 0 ? `${seconds / 60} minute${seconds === 60 ? '' : 's'}` : `${seconds} seconds`);

  const stateLine = $derived.by(() => {
    switch (recorder.view) {
      case 'buffering':
      case 'game':
        return 'Yoink is recording.';
      case 'paused':
        return 'The recorder is paused.';
      case 'waiting':
        return 'The recorder is waiting for a game.';
      case 'starting':
        return 'The recorder is starting.';
      case 'error':
        return 'The recorder has stopped because of an error.';
      case 'nodaemon':
        return 'The recorder is not running.';
    }
  });

  /** The buddy sleeps while the recorder is paused or not running (5.4). */
  const sleepy = $derived(recorder.view === 'paused' || recorder.view === 'nodaemon');

  const totals = $derived(`${formatCount(all.length, 'clip')} · ${formatBytes(listing?.total_bytes ?? 0)}`);

  let status: StatusMessage | null = $state(null);

  function say(text: string, tone: StatusMessage['tone'] = 'err') {
    status = { text, tone, transient: true };
  }

  // ---------------------------------------------------------------------------------------------
  // Elements and layout

  let area: HTMLDivElement | undefined = $state();
  let listbox: HTMLDivElement | undefined = $state();
  let searchEl: HTMLInputElement | undefined = $state();
  let areaWidth = $state(0);
  // Reactive so child ClipCell `$effect`s register immediately even when mounted before onMount.
  let loader = $state.raw<ThumbLoader | null>(null);

  function cellEl(path: string): HTMLElement | null {
    return listbox?.querySelector<HTMLElement>(`[data-path="${CSS.escape(path)}"]`) ?? null;
  }

  /** Columns of the grid that holds `path`, read from the rendered layout. */
  function columnsAt(path: string): number {
    const grid = cellEl(path)?.parentElement;
    if (!grid) return 1;
    const tracks = getComputedStyle(grid).gridTemplateColumns.split(' ').filter((t) => t !== '');
    return Math.max(1, tracks.length);
  }

  /**
   * Height a day group would have, for `contain-intrinsic-size`, so scrolling past groups that are
   * not rendered keeps the scrollbar honest. Computed from the tokens and the area width.
   */
  const groupHeight = $derived.by(() => {
    if (areaWidth <= 0) return () => 0;
    const pad = tokenPx('--clips-pad-x');
    const colGap = tokenPx('--clips-col-gap');
    const rowGap = tokenPx('--clips-row-gap');
    const min = tokenPx('--clips-col-min');
    const inner = Math.max(min, areaWidth - 2 * pad);
    const cols = Math.max(1, Math.floor((inner + colGap) / (min + colGap)));
    const colW = (inner - (cols - 1) * colGap) / cols;
    const cell =
      (colW * 9) / 16 +
      tokenPx('--clips-title-gap') +
      tokenPx('--lh-label') +
      tokenPx('--clips-meta-gap') +
      tokenPx('--lh-small');
    const header = tokenPx('--lh-title-s') + tokenPx('--clips-day-below');
    return (n: number) => {
      const rows = Math.ceil(n / cols);
      return Math.round(header + rows * cell + (rows - 1) * rowGap);
    };
  });

  // ---------------------------------------------------------------------------------------------
  // Selection

  // Only a deliberate act selects: a check, Ctrl or Shift with a click, a box, or the keys. Each
  // adds or takes out exactly the clips it touches, and nothing in between.

  function toggle(path: string) {
    if (library.selected.has(path)) library.selected.delete(path);
    else library.selected.add(path);
    library.focus = path;
  }

  function clearSelection() {
    library.selected.clear();
  }

  /** Clear (or Escape) on the selection bar: the bar goes away, so focus that was in it moves
   *  to the grid's focused clip. */
  function clearFromBar() {
    const inBar = barSlot?.contains(document.activeElement) ?? false;
    clearSelection();
    const to = library.focus ?? shown[0]?.path;
    if (inBar && to) void focusCell(to);
  }

  /** What a key acts on: the selected clips, or the focused one when none is selected. */
  function targets(focused: ClipEntry): ClipEntry[] {
    return selection.length > 0 ? selection : [focused];
  }

  /** The check on a day header: the whole day joins the selection, or leaves it when all of it was in. */
  function onSelectDay(g: Group) {
    const all = g.clips.every((c) => library.selected.has(c.path));
    for (const c of g.clips) {
      if (all) library.selected.delete(c.path);
      else library.selected.add(c.path);
    }
    const first = g.clips[0];
    if (first && !all) library.focus = first.path;
  }

  function selectAll() {
    for (const c of shown) library.selected.add(c.path);
  }

  async function focusCell(path: string) {
    library.focus = path;
    await tick();
    const el = cellEl(path);
    el?.focus({ preventScroll: true });
    el?.scrollIntoView({ block: 'nearest' });
  }

  /** A click opens the clip; with Ctrl or Shift it selects it, or takes it out. */
  function onCellClick(e: MouseEvent, clip: ClipEntry) {
    if (renaming === clip.path) return;
    if (e.ctrlKey || e.shiftKey) toggle(clip.path);
    else if (clip.readable) {
      dropSecondClick(e);
      open(clip);
    }
  }

  // Drawing a box over the clips (5.5).
  /** What was selected before the box, for Escape. */
  let before: string[] = [];
  /** What stays selected whatever the box covers (Ctrl or Shift held at its start). */
  let kept = new Set<string>();

  const marquee = new Marquee({
    area: () => area,
    begin: (add) => {
      before = [...library.selected];
      kept = new Set(add ? before : []);
    },
    change: (box) => {
      const now = new Set(kept);
      for (const day of listbox?.querySelectorAll<HTMLElement>('.day') ?? []) {
        // Days outside the box are skipped, so clips far away are not measured.
        if (!overlaps(day.getBoundingClientRect(), box)) continue;
        for (const el of day.querySelectorAll<HTMLElement>('[data-path]')) {
          const path = el.dataset['path'];
          if (path && overlaps(el.getBoundingClientRect(), box)) now.add(path);
        }
      }
      for (const p of [...library.selected]) if (!now.has(p)) library.selected.delete(p);
      for (const p of now) library.selected.add(p);
    },
    end: () => {
      // The keys work on the clips just selected.
      const first = selection[0]?.path;
      if (!first) return;
      library.focus = first;
      cellEl(first)?.focus({ preventScroll: true });
    },
    cancel: () => {
      library.selected.clear();
      for (const p of before) library.selected.add(p);
    },
    tap: (e) => {
      // A click beside the clips clears the selection.
      if (e.ctrlKey || e.shiftKey) return;
      if (e.target instanceof Element && !e.target.closest('.cell')) clearSelection();
    },
  });

  function open(clip: ClipEntry) {
    if (clip.readable) nav.openEditor(clip.path);
  }

  // ---------------------------------------------------------------------------------------------
  // Keyboard (5.3)

  /** The clip `key` moves to from `path`, following the rendered rows across day groups. */
  function target(path: string, key: string): string | null {
    const i = indexOf.get(path);
    if (i === undefined) return shown[0]?.path ?? null;
    if (key === 'ArrowLeft') return shown[Math.max(0, i - 1)]?.path ?? null;
    if (key === 'ArrowRight') return shown[Math.min(shown.length - 1, i + 1)]?.path ?? null;
    if (key === 'Home') return shown[0]?.path ?? null;
    if (key === 'End') return shown[shown.length - 1]?.path ?? null;

    // Up and down: the same column in the row above or below, which may be in another group.
    const cols = columnsAt(path);
    const gi = groups.findIndex((g) => g.clips.some((c) => c.path === path));
    const group = groups[gi];
    if (!group) return null;
    const j = group.clips.findIndex((c) => c.path === path);
    const col = j % cols;
    if (key === 'ArrowDown') {
      if (j + cols < group.clips.length) return group.clips[j + cols]?.path ?? null;
      // Last row of the group: below in the same group if that row is longer, else next group.
      const lastRowStart = Math.floor((group.clips.length - 1) / cols) * cols;
      if (j < lastRowStart) return group.clips[group.clips.length - 1]?.path ?? null;
      const next = groups[gi + 1];
      if (!next) return null;
      return next.clips[Math.min(col, next.clips.length - 1)]?.path ?? null;
    }
    if (key === 'ArrowUp') {
      if (j - cols >= 0) return group.clips[j - cols]?.path ?? null;
      const prev = groups[gi - 1];
      if (!prev) return null;
      const lastRowStart = Math.floor((prev.clips.length - 1) / cols) * cols;
      return prev.clips[Math.min(lastRowStart + col, prev.clips.length - 1)]?.path ?? null;
    }
    return null;
  }

  function onGridKey(e: KeyboardEvent) {
    // Keys typed into the rename field stay there.
    if (e.target instanceof HTMLInputElement) return;
    const current = tabStopPath;
    const clip = current ? shown[indexOf.get(current) ?? -1] : undefined;
    const ctrl = e.ctrlKey && !e.altKey && !e.metaKey;
    switch (e.key) {
      case 'ArrowLeft':
      case 'ArrowRight':
      case 'ArrowUp':
      case 'ArrowDown':
      case 'Home':
      case 'End': {
        if (!current) return;
        e.preventDefault();
        const to = target(current, e.key);
        if (!to) return;
        // Shift selects the clip it starts from and the one it comes to.
        if (e.shiftKey) {
          library.selected.add(current);
          library.selected.add(to);
        }
        void focusCell(to);
        return;
      }
      case ' ':
        if (!clip) return;
        e.preventDefault();
        toggle(clip.path);
        return;
      case 'Enter':
        if (!clip) return;
        e.preventDefault();
        open(clip);
        return;
      case 'F2':
        if (!clip) return;
        e.preventDefault();
        startRename(clip);
        return;
      case 'Delete':
        if (!clip) return;
        e.preventDefault();
        askDelete(targets(clip), cellEl(targets(clip)[0]?.path ?? clip.path) ?? undefined);
        return;
      case 'Escape':
        if (library.selected.size > 0) {
          e.preventDefault();
          clearSelection();
        }
        return;
      case 'ContextMenu':
        if (!clip) return;
        e.preventDefault();
        openMenu(clip, cellEl(clip.path) ?? undefined);
        return;
      case 'F10':
        if (!clip || !e.shiftKey) return;
        e.preventDefault();
        openMenu(clip, cellEl(clip.path) ?? undefined);
        return;
    }
    if (ctrl && !e.shiftKey && (e.key === 'a' || e.key === 'A')) {
      e.preventDefault();
      selectAll();
    } else if (ctrl && !e.shiftKey && (e.key === 'c' || e.key === 'C')) {
      e.preventDefault();
      if (clip) void copy(targets(clip));
    }
  }

  function onWindowKey(e: KeyboardEvent) {
    if (e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey && (e.key === 'f' || e.key === 'F')) {
      e.preventDefault();
      searchEl?.focus();
      searchEl?.select();
    }
  }

  function onSearchKey(e: KeyboardEvent) {
    if (e.key === 'Escape' && library.query !== '') {
      e.preventDefault();
      library.query = '';
    }
  }

  // ---------------------------------------------------------------------------------------------
  // Rename (F2)

  let renaming: string | null = $state(null);
  let renameError: string | null = $state(null);
  let renameBusy = false;

  function startRename(clip: ClipEntry) {
    if (batchExport.includes(clip.path)) {
      say(busyText());
      return;
    }
    library.focus = clip.path;
    renameError = null;
    renaming = clip.path;
  }

  function cancelRename() {
    if (renameBusy) return;
    const was = renaming;
    renaming = null;
    renameError = null;
    if (was) void focusCell(was);
  }

  async function commitRename(path: string, name: string) {
    const clip = all.find((c) => c.path === path);
    if (!clip || renameBusy) return;
    const dot = clip.file_name.lastIndexOf('.');
    const stem = dot > 0 ? clip.file_name.slice(0, dot) : clip.file_name;
    if (name.trim() === stem) {
      cancelRename();
      return;
    }
    renameBusy = true;
    try {
      const entry = await library.rename(path, name);
      renameBusy = false;
      renaming = null;
      renameError = null;
      await focusCell(entry.path);
    } catch (e) {
      renameBusy = false;
      renameError = BackendError.from(e).message;
    }
  }

  // ---------------------------------------------------------------------------------------------
  // Delete (confirm popover)

  let deleteOpen = $state(false);
  let deleteAnchor: HTMLElement | undefined = $state();
  let deletePaths: string[] = $state([]);
  let deleteBusy = $state(false);
  let deletePlacement: Placement = $state('bottom-start');

  /** What the toolbar says when a clip that is being exported would be renamed or deleted. */
  function busyText(): string {
    return batchExport.kind === 'share'
      ? 'Wait until the copy is ready to change the clip'
      : 'Wait until the export is done to change the clips in it';
  }

  function askDelete(clips: ClipEntry[], anchor: HTMLElement | undefined, placement: Placement = 'bottom-start') {
    const paths = clips.map((c) => c.path);
    if (paths.length === 0 || !anchor) return;
    if (paths.some((p) => batchExport.includes(p))) {
      say(busyText());
      return;
    }
    deletePlacement = placement;
    deletePaths = paths;
    deleteAnchor = anchor;
    deleteOpen = true;
  }

  async function confirmDelete() {
    const paths = deletePaths;
    // The clip after the last deleted one (else the one before the first) gets the focus.
    const gone = new Set(paths);
    const last = Math.max(...paths.map((p) => indexOf.get(p) ?? -1));
    const first = Math.min(...paths.map((p) => indexOf.get(p) ?? shown.length));
    const after = shown.slice(last + 1).find((c) => !gone.has(c.path));
    const before = shown.slice(0, first).reverse().find((c) => !gone.has(c.path));
    const next = (after ?? before)?.path ?? null;

    deleteBusy = true;
    const { failed } = await library.remove(paths);
    deleteBusy = false;
    deleteOpen = false;
    if (failed > 0) say(`${formatCount(failed, 'clip')} could not be deleted`);
    if (next && indexOf.has(next)) await focusCell(next);
  }

  // ---------------------------------------------------------------------------------------------
  // Context menu, copy, reveal

  let menuOpen = $state(false);
  let menuAnchor: Anchor | undefined = $state();
  let menuItems: MenuEntry[] = $state([]);

  function openMenu(clip: ClipEntry, anchor: Anchor | undefined) {
    if (!anchor) return;
    library.focus = clip.path;
    const cell = cellEl(clip.path) ?? undefined;
    // On a clip of a selection of several, the menu acts on all of them (5.5); on any other clip
    // it acts on that one and leaves the selection alone.
    const many = selection.length > 1 && library.selected.has(clip.path);
    if (many) {
      const n = selection.length;
      const open1: MenuEntry[] = clip.readable ? [{ label: 'Open', shortcut: 'Enter', onselect: () => open(clip) }] : [];
      menuItems = [
        ...open1,
        { label: `Share ${n} clips`, disabled: !canExportSelection, onselect: () => share(selection) },
        { label: `Export ${n} clips…`, disabled: !canExportSelection, onselect: () => void openExport() },
        { label: 'Show in folder', onselect: () => void revealSelection() },
        { label: 'Copy files', shortcut: 'Ctrl C', disabled: !canCopySelection, onselect: () => void copy(selection) },
        { label: `Delete ${n} clips`, shortcut: 'Del', onselect: () => askDelete(selection, cell) },
      ];
      menuAnchor = anchor;
      menuOpen = true;
      return;
    }
    const rename: MenuEntry = { label: 'Rename', shortcut: 'F2', onselect: () => startRename(clip) };
    const remove: MenuEntry = { label: 'Delete', shortcut: 'Del', onselect: () => askDelete([clip], cell) };
    const reveal: MenuEntry = { label: 'Show in folder', onselect: () => void revealClip(clip) };
    menuItems = clip.readable
      ? [
          { label: 'Open', shortcut: 'Enter', onselect: () => open(clip) },
          { label: 'Share', disabled: library.ffmpegMissing, onselect: () => share([clip]) },
          { label: 'Export…', onselect: () => open(clip) },
          reveal,
          { label: 'Copy file', shortcut: 'Ctrl C', onselect: () => void copy([clip]) },
          rename,
          remove,
        ]
      : [reveal, rename, remove];
    menuAnchor = anchor;
    menuOpen = true;
  }

  function onContextMenu(e: MouseEvent, clip: ClipEntry) {
    e.preventDefault();
    openMenu(clip, { x: e.clientX, y: e.clientY });
  }

  async function copy(clips: ClipEntry[]) {
    const paths = clips.filter((c) => c.readable).map((c) => c.path);
    if (paths.length === 0) return;
    try {
      await backend.clipCopyToClipboard(paths);
      say(paths.length === 1 ? 'Copied to clipboard' : `${formatCount(paths.length, 'clip')} copied to clipboard`, 'ok');
    } catch (e) {
      say(BackendError.from(e).message);
    }
  }

  /** Copies small enough for a chat, on the clipboard and not in the export folder (5.6). */
  function share(clips: ClipEntry[]) {
    if (batchExport.busy) {
      say(batchExport.kind === 'share' ? 'Wait until the last copy is ready' : 'Wait until the export is done');
      return;
    }
    void batchExport.share(clips.filter((c) => c.readable).map(shareSource));
  }

  /** Explorer with the selected clips selected: one window for each folder they are in. */
  async function revealSelection() {
    const paths = selection.map((c) => c.path);
    if (paths.length === 0) return;
    try {
      await backend.clipRevealMany(paths);
    } catch (e) {
      say(BackendError.from(e).message);
    }
  }

  async function revealExports() {
    const message = await batchExport.reveal();
    if (message) say(message);
  }

  // ---------------------------------------------------------------------------------------------
  // Exporting several clips (5.5)

  const canExportSelection = $derived(!library.ffmpegMissing && selection.some((c) => c.readable));
  const canCopySelection = $derived(selection.some((c) => c.readable));
  let exportOpen = $state(false);
  let exportEl: HTMLButtonElement | undefined = $state();
  let barSlot: HTMLDivElement | undefined = $state();
  /** The clips the export popover was opened for. */
  let exportChosen: ClipEntry[] = $state.raw([]);

  /** Opens the export popover on the selection bar's Export… (from the bar or the menu). */
  async function openExport() {
    if (!canExportSelection || batchExport.busy) return;
    await tick();
    if (!exportEl) return;
    exportChosen = selection;
    exportOpen = true;
  }

  async function revealClip(clip: ClipEntry) {
    try {
      await backend.clipReveal(clip.path);
    } catch (e) {
      say(BackendError.from(e).message);
    }
  }

  async function openFolder() {
    try {
      await backend.libraryOpenFolder();
    } catch (e) {
      say(BackendError.from(e).message);
    }
  }

  // ---------------------------------------------------------------------------------------------
  // Lazy images and refresh

  function onNear(path: string) {
    const current = loader;
    return (el: HTMLElement) => {
      current?.watch(el, () => library.loadThumb(path));
      return () => current?.unwatch(el);
    };
  }

  onMount(() => {
    loader = new ThumbLoader(area ?? null);
    void library.refresh().then(async () => {
      // Back from the editor: where the list was.
      await tick();
      if (area) area.scrollTop = library.scrollTop;
      // The keys work at once on the clip that was open.
      if (library.focus !== null && document.activeElement === document.body) {
        cellEl(library.focus)?.focus({ preventScroll: true });
      }
    });
    void library.checkFfmpeg();
    const unsubscribe = backend.subscribe(['clips']);
    const offSaved = backend.on('clip.saved', () => void library.refresh());
    const onFocus = () => library.refreshSoon();
    const onVisible = () => {
      if (document.visibilityState === 'visible') library.refreshSoon();
    };
    window.addEventListener('focus', onFocus);
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      marquee.destroy();
      batchExport.seen();
      unsubscribe();
      offSaved();
      window.removeEventListener('focus', onFocus);
      document.removeEventListener('visibilitychange', onVisible);
      loader?.disconnect();
      loader = null;
    };
  });
</script>

<svelte:window onkeydown={onWindowKey} />

<section class="clips" aria-label="Clips">
  {#if folderNotice}
    <div class="notice">
      <NoticeBar
        tone={folderNotice.tone}
        message={folderNotice.text}
        action="Choose folder…"
        onaction={() => nav.go('settings', 'storage')}
      />
    </div>
  {:else if library.error}
    <div class="notice"><NoticeBar tone="err" message={library.error} /></div>
  {:else if library.ffmpegMissing && all.length > 0}
    <div class="notice">
      <NoticeBar
        message="FFmpeg was not found, so thumbnails cannot be made."
        action="Open settings"
        onaction={() => nav.go('settings', 'general')}
      />
    </div>
  {/if}

  <div class="toolbar">
    <div class="game">
      <Select label="Game" options={gameOptions} bind:value={library.game} />
    </div>
    <div class="search">
      <TextField
        type="search"
        icon="search"
        label="Search clips"
        placeholder="Search clips"
        bind:value={library.query}
        bind:el={searchEl}
        onkeydown={onSearchKey}
      />
    </div>
    <span class="spacer"></span>
    <InlineStatus message={status} />
    <span class="count small">{listing?.state === 'ok' ? totals : ''}</span>
    <Button onclick={openFolder} disabled={listing?.state !== 'ok'}>Open folder</Button>
  </div>

  <!-- svelte-ignore a11y_no_static_element_interactions (drawing a box is a pointer shortcut; the keys are the listbox's) -->
  <div
    class="grid-area"
    bind:this={area}
    bind:clientWidth={areaWidth}
    onpointerdown={(e) => {
      if (page === 'grid') marquee.down(e);
    }}
    onscroll={() => {
      if (area) library.scrollTop = area.scrollTop;
    }}
  >
    {#if page === 'empty'}
      <div class="centered empty">
        <Buddy pose={sleepy ? 'sleepy' : 'hello'} size="var(--buddy-l)" />
        <h1 class="display headline">Nothing yoinked yet</h1>
        <p class="body hint">Press <Keys combo={hotkey} /> to save the last {lengthText}.</p>
        <p class="small state">{stateLine}</p>
        <div class="action"><Button onclick={() => nav.go('settings')}>Open settings</Button></div>
      </div>
    {:else if page === 'noresults'}
      <div class="centered noresults">
        <Buddy pose="oops" size="var(--buddy-ml)" />
        <p class="body hint">No clips match “{library.query.trim()}”.</p>
        <div class="action"><Button variant="ghost" onclick={() => (library.query = '')}>Clear search</Button></div>
      </div>
    {:else if page === 'grid'}
      <!-- svelte-ignore a11y_interactive_supports_focus (focus is on the options: roving tabindex) -->
      <div
        class={['days', { room: barShown }]}
        role="listbox"
        aria-label="Clips"
        aria-multiselectable="true"
        tabindex="-1"
        bind:this={listbox}
        onkeydown={onGridKey}
      >
        {#each groups as g (g.day)}
          <div
            class="day"
            role="group"
            aria-labelledby={`day-${g.day}`}
            style:contain-intrinsic-size={`auto ${groupHeight(g.clips.length)}px`}
          >
            <DayHeader
              id={`day-${g.day}`}
              label={g.label}
              count={g.clips.length}
              allSelected={g.clips.every((c) => library.selected.has(c.path))}
              {selecting}
              onselectday={() => onSelectDay(g)}
            />
            <div class="grid">
              {#each g.clips as clip (clip.path)}
                <ClipCell
                  {clip}
                  thumb={library.thumbs[clip.path]}
                  strip={library.strips[clip.path]}
                  noThumb={library.ffmpegMissing}
                  selected={library.selected.has(clip.path)}
                  {selecting}
                  tabStop={clip.path === tabStopPath}
                  renaming={renaming === clip.path}
                  renameError={renaming === clip.path ? renameError : null}
                  onnear={onNear(clip.path)}
                  onrest={() => void library.loadStrip(clip.path)}
                  onclick={(e) => onCellClick(e, clip)}
                  oncontextmenu={(e) => onContextMenu(e, clip)}
                  oncheck={() => toggle(clip.path)}
                  onshare={library.ffmpegMissing ? undefined : () => share([clip])}
                  onfocus={() => (library.focus = clip.path)}
                  onrenamecommit={(name) => void commitRename(clip.path, name)}
                  onrenamecancel={cancelRename}
                />
              {/each}
            </div>
          </div>
        {/each}
      </div>
    {/if}
    {#if marquee.box}
      {const b = $derived(marquee.box)}
      <div
        class="box"
        aria-hidden="true"
        style:left={`${b.left}px`}
        style:top={`${b.top}px`}
        style:width={`${b.right - b.left}px`}
        style:height={`${b.bottom - b.top}px`}
      ></div>
    {/if}
  </div>

  {#if barShown && page === 'grid'}
    <div class="bar-slot" bind:this={barSlot} out:barOut>
      <SelectionBar
        count={selection.length}
        bytes={selectionBytes}
        allSelected={selection.length === shown.length}
        canExport={canExportSelection}
        canCopy={canCopySelection}
        bind:exportEl
        onselectall={selectAll}
        onclear={clearFromBar}
        onexport={() => void openExport()}
        onshare={() => share(selection)}
        oncopy={() => void copy(selection)}
        onreveal={() => void revealSelection()}
        ondelete={(anchor) => askDelete(selection, anchor, 'top')}
        onrevealexports={() => void revealExports()}
        onfailures={() => cards.show('export-failures')}
      />
    </div>
  {/if}
</section>

<Menu bind:open={menuOpen} anchor={menuAnchor} label="Clip" items={menuItems} />

<Popover bind:open={exportOpen} anchor={exportEl} placement="top" label="Export clips" trap>
  <BatchExportForm chosen={exportChosen} onstart={() => (exportOpen = false)} onerror={(m) => say(m)} />
</Popover>

<Popover bind:open={deleteOpen} anchor={deleteAnchor} placement={deletePlacement} label="Move to Recycle Bin">
  <div class="confirm">
    <p class="body">
      {deletePaths.length === 1 ? 'Move to Recycle Bin?' : `Move ${deletePaths.length} clips to Recycle Bin?`}
    </p>
    <div class="actions">
      <Button onclick={() => (deleteOpen = false)}>Cancel</Button>
      <Button variant="danger" disabled={deleteBusy} onclick={() => void confirmDelete()}>Delete</Button>
    </div>
  </div>
</Popover>

<style>
  .clips {
    position: relative;
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }

  /* Notice banners sit inside the view's side padding, not flush with the window's edges. */
  .notice {
    flex: none;
    padding: var(--clips-notice-top) var(--clips-pad-x) 0;
  }

  .toolbar {
    display: flex;
    align-items: center;
    gap: var(--s-12);
    height: var(--clips-toolbar-h);
    padding: 0 var(--clips-pad-x);
    flex: none;
  }

  .game {
    display: flex;
    min-width: 0;
    max-width: var(--clips-filter-max-w);
  }

  .search {
    flex: none;
    width: var(--clips-search-w);
  }

  .spacer {
    flex: 1;
  }

  .count {
    color: var(--fg-1);
    white-space: nowrap;
  }

  .grid-area {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: auto;
  }

  /* The selection box (5.5), in the content of the grid, so it scrolls with it. */
  .box {
    position: absolute;
    border: var(--hairline) solid var(--accent);
    border-radius: var(--r-1);
    background: var(--accent-soft);
    box-sizing: border-box;
    pointer-events: none;
  }

  /* The grid's padding (8 24 24). The 24 px at the sides sit inside each day group, so the lift
     shadow, the selection ring and the focus outline stay inside the group's paint containment
     (content-visibility). */
  .days {
    padding: var(--clips-grid-pad-top) 0 var(--clips-grid-pad-bottom);
    transition: padding-bottom var(--t-panel) var(--ease);
  }

  .days:focus {
    outline: none;
  }

  /* Room under the last row for the selection bar (5.5). It goes with the bar, so a list at its
     end glides back instead of jumping. */
  .days.room {
    padding-bottom: calc(var(--clips-bar-h) + 2 * var(--clips-bar-bottom));
  }

  /* The selection bar floats 24 px above the bottom of the grid, centered, within the view's
     side padding; only the bar itself takes the pointer. */
  .bar-slot {
    position: absolute;
    left: var(--clips-pad-x);
    right: var(--clips-pad-x);
    bottom: var(--clips-bar-bottom);
    display: flex;
    justify-content: center;
    pointer-events: none;
  }

  .bar-slot > :global(*) {
    pointer-events: auto;
  }

  .day {
    content-visibility: auto;
    padding: 0 var(--clips-pad-x);
  }

  .day + .day {
    margin-top: var(--clips-day-gap);
  }

  .day > :global(.header) {
    margin-bottom: var(--clips-day-below);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(var(--clips-col-min), 1fr));
    gap: var(--clips-row-gap) var(--clips-col-gap);
  }

  /* The two centered blocks (5.4): the empty library and no results. */
  .centered {
    display: flex;
    flex-direction: column;
    align-items: center;
    max-width: var(--clips-empty-w);
    margin: 0 auto;
    padding: 0 var(--clips-pad-x);
    box-sizing: content-box;
    text-align: center;
  }

  .empty {
    margin-top: var(--clips-empty-top);
  }

  .noresults {
    margin-top: var(--clips-noresults-top);
  }

  .headline {
    margin-top: var(--clips-empty-gap-buddy);
  }

  .hint {
    color: var(--fg-1);
  }

  .empty .hint {
    margin-top: var(--clips-empty-gap-line);
  }

  .noresults .hint {
    margin-top: var(--clips-noresults-gap-buddy);
  }

  .state {
    margin-top: var(--clips-empty-gap-line);
    color: var(--fg-2);
  }

  .empty .action {
    margin-top: var(--clips-empty-gap-action);
  }

  .noresults .action {
    margin-top: var(--clips-empty-gap-line);
  }

  .confirm {
    display: flex;
    flex-direction: column;
    gap: var(--s-12);
    padding: var(--s-8);
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--s-8);
  }
</style>
