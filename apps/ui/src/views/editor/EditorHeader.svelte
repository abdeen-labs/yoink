<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The editor header in the top bar (ui-spec 6.1): back to Clips; 16 px on, the game dot and the
     clip's name (click to rename, library clips only) with its metadata under it, both lines
     centered in the bar; at the right a status slot, Show in folder, Save…, Share and Export….
     In a narrow window Save… and Share are only their icons. -->
<script lang="ts">
  import '../../styles/tokens-editor.css';
  import { tick } from 'svelte';
  import { backend, BackendError } from '../../lib/api';
  import { formatBytes, formatClock, formatDayHeader, formatVideoMode } from '../../lib/format';
  import { editor } from '../../lib/stores/editor.svelte';
  import { SHARE_TIP } from '../../lib/share';
  import { batchExport } from '../../lib/stores/batch-export.svelte';
  import { EXPORT_BUTTON_ID, exportPanel, shareOpenClip } from '../../lib/stores/export.svelte';
  import { library } from '../../lib/stores/library.svelte';
  import { nav } from '../../lib/stores/nav.svelte';
  import { trimSave } from '../../lib/stores/trim-save.svelte';
  import { SAVE_TIP } from '../../lib/trim-save';
  import Button from '../../lib/ui/Button.svelte';
  import GameDot from '../../lib/ui/GameDot.svelte';
  import InlineStatus from '../../lib/ui/InlineStatus.svelte';
  import TextField from '../../lib/ui/TextField.svelte';
  import { tooltip } from '../../lib/ui/tooltip-action.svelte';

  const open = $derived(editor.open);
  const clip = $derived(open?.clip ?? null);
  const fileName = $derived(clip?.file_name ?? nav.clip?.slice(nav.clip.lastIndexOf('\\') + 1) ?? '');
  const stem = $derived(fileName.replace(/\.mp4$/i, ''));

  function shortDuration(s: number): string {
    const tenths = Math.floor(s * 10 + 1e-6);
    const m = Math.floor(tenths / 600);
    const sec = Math.floor((tenths % 600) / 10);
    return `${m}:${String(sec).padStart(2, '0')}.${tenths % 10}`;
  }

  const meta = $derived(
    open && clip
      ? [
          `${formatDayHeader(clip.created_ms)} ${formatClock(clip.created_ms)}`,
          shortDuration(open.duration_s),
          formatVideoMode(open.height, open.fps),
          formatBytes(clip.bytes),
        ].join(' · ')
      : '',
  );

  let renaming = $state(false);
  let busy = $state(false);
  let value = $state('');
  let input: HTMLInputElement | undefined = $state();
  let titleButton: HTMLButtonElement | undefined = $state();

  async function startRename() {
    if (!open?.in_library) return;
    value = stem;
    renaming = true;
    await tick();
    input?.focus();
    input?.select();
  }

  async function commit() {
    if (!open || busy || !renaming) return;
    const name = value.trim();
    if (name === stem || name === '') {
      cancel();
      return;
    }
    busy = true;
    try {
      // Through the library store, so the grid shows the new name.
      const entry = await library.rename(open.clip.path, name);
      editor.renamed(entry);
      nav.clip = entry.path;
      renaming = false;
      editor.status = { text: 'Renamed', tone: 'ok', transient: true };
      await tick();
      titleButton?.focus();
    } catch (e) {
      editor.status = { text: BackendError.from(e).message, tone: 'err', transient: true };
      input?.focus();
    } finally {
      busy = false;
    }
  }

  function cancel() {
    if (busy) return;
    renaming = false;
    void tick().then(() => titleButton?.focus());
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'Enter') {
      e.preventDefault();
      void commit();
    } else if (e.key === 'Escape') {
      // Cancels the rename only; Escape does not leave the editor from here.
      e.preventDefault();
      e.stopPropagation();
      cancel();
    }
  }

  async function reveal() {
    if (!clip) return;
    try {
      await backend.clipReveal(clip.path);
    } catch (e) {
      editor.status = { text: BackendError.from(e).message, tone: 'err', transient: true };
    }
  }
</script>

<!-- Part of the window's title bar (D-49): the empty parts, the game dot, a title that cannot be
     renamed and the metadata drag the window; the buttons and the name field never do. -->
<div class="header" data-tauri-drag-region>
  <Button icon="chevron-left" shortcut="Esc" onclick={() => nav.go('clips')}>Clips</Button>
  <div class="title-block" data-tauri-drag-region="deep">
    <span class="dot">{#if open}<GameDot game={open.clip.game} />{/if}</span>
    {#if renaming}
      <div class="rename" data-tauri-drag-region="false">
        <TextField
          bind:value
          bind:el={input}
          compact
          label="Clip name"
          disabled={busy}
          {onkeydown}
          onblur={() => {
            if (!busy) void commit();
          }}
        />
      </div>
    {:else if open?.in_library}
      <button
        type="button"
        class="clip-title label"
        bind:this={titleButton}
        aria-label="Rename {stem}"
        title={stem}
        onclick={startRename}>{stem}</button
      >
    {:else}
      <span class="clip-title label static" title={stem}>{stem}</span>
    {/if}
    <span class="meta small">{meta}</span>
  </div>
  <div class="actions" data-tauri-drag-region>
    <span class="status-slot"><InlineStatus message={editor.status} /></span>
    <Button icon="folder" label="Show in folder" disabled={!clip} onclick={reveal} />
    <span
      class={['export-wrap', 'foldable', { missing: trimSave.blocked !== null }]}
      {@attach tooltip(() => trimSave.blocked ?? { text: SAVE_TIP, shortcut: 'Ctrl+S' })}
    >
      <Button icon="save" disabled={!open || trimSave.blocked !== null} onclick={() => trimSave.ask()}>Save…</Button>
    </span>
    <span class={['export-wrap', 'foldable', { missing: editor.ffmpegMissing }]} {@attach tooltip(() => editor.ffmpegMissing ? 'FFmpeg was not found' : SHARE_TIP)}>
      <Button
        icon="share"
        disabled={!open || editor.ffmpegMissing || batchExport.busy || exportPanel.busy || editor.savingTrim}
        onclick={shareOpenClip}
      >
        Share
      </Button>
    </span>
    <span class={['export-wrap', { missing: editor.ffmpegMissing }]} {@attach tooltip(() => editor.ffmpegMissing ? 'FFmpeg was not found' : '')}>
      <Button
        id={EXPORT_BUTTON_ID}
        variant="primary"
        icon="sparkle"
        shortcut="Ctrl+E"
        disabled={!open || editor.ffmpegMissing}
        pressed={editor.exportOpen}
        aria-controls={editor.exportOpen ? 'export-panel' : undefined}
        onclick={() => exportPanel.toggle()}
      >
        Export…
      </Button>
    </span>
  </div>
</div>

<style>
  .header {
    display: flex;
    align-items: center;
    gap: var(--s-16);
    flex: 1;
    min-width: 0;
    height: 100%;
    padding-right: var(--s-16);
    container-type: inline-size;
  }

  /* The game dot beside the title (20) and the metadata (16) under the title: both lines
     centered in the 52 px bar. */
  .title-block {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    grid-template-rows: auto auto;
    align-items: center;
    column-gap: var(--s-8);
    min-width: 0;
    flex: 1;
  }

  .dot {
    display: flex;
    grid-row: 1;
    grid-column: 1;
  }

  .rename,
  .clip-title,
  .meta {
    grid-column: 2;
  }

  .clip-title {
    max-width: 100%;
    margin: 0;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--fg-0);
    text-align: left;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    justify-self: start;
  }

  button.clip-title {
    cursor: text;
  }

  button.clip-title:hover {
    text-decoration: underline;
    text-decoration-color: var(--fg-2);
  }

  .rename {
    display: flex;
    max-width: var(--ed-title-max);
  }

  .meta {
    color: var(--fg-1);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* A button that cannot be used (FFmpeg missing, nothing trimmed) lets the pointer through to the tooltip. */
  .export-wrap {
    display: inline-flex;
  }

  .missing > :global(.btn) {
    pointer-events: none;
  }

  .actions {
    display: flex;
    align-items: center;
    gap: var(--s-8);
    flex: 0 1 auto;
    min-width: 0;
  }

  /* The message gives way before the buttons do. */
  .status-slot {
    display: flex;
    min-width: 0;
  }

  .status-slot :global(.status > span) {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* Too narrow for the title beside three labels: Save… and Share become circles with their
     icon. The label stays for assistive tech, and the tooltip names the button. */
  @container (max-width: 720px) {
    .foldable > :global(.btn) {
      position: relative;
      width: var(--h-control);
      padding: 0;
    }

    .foldable > :global(.btn .text) {
      position: absolute;
      width: var(--hairline);
      height: var(--hairline);
      overflow: hidden;
      clip-path: inset(50%);
    }
  }
</style>
