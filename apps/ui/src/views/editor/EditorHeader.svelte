<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The editor header in the top bar (ui-spec 6.1): back to Clips, the clip's name (click to
     rename, library clips only), its metadata, a status slot, Show in folder and Export…. -->
<script lang="ts">
  import { tick } from 'svelte';
  import { backend, BackendError } from '../../lib/api';
  import { formatBytes, formatClock, formatDayHeader, formatVideoMode } from '../../lib/format';
  import { editor } from '../../lib/stores/editor.svelte';
  import { EXPORT_BUTTON_ID, exportPanel } from '../../lib/stores/export.svelte';
  import { library } from '../../lib/stores/library.svelte';
  import { nav } from '../../lib/stores/nav.svelte';
  import Button from '../../lib/ui/Button.svelte';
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

<div class="header">
  <Button variant="ghost" icon="chevron-left" shortcut="Esc" onclick={() => nav.go('clips')}>Clips</Button>
  <div class="title-block">
    {#if renaming}
      <div class="rename">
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
  <div class="actions">
    <InlineStatus message={editor.status} />
    <Button disabled={!clip} onclick={reveal}>Show in folder</Button>
    <span class="export-wrap" class:missing={editor.ffmpegMissing} use:tooltip={editor.ffmpegMissing ? 'FFmpeg was not found' : ''}>
      <Button
        id={EXPORT_BUTTON_ID}
        variant="primary"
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
    gap: var(--s-12);
    flex: 1;
    min-width: 0;
    height: 100%;
    padding-right: var(--s-16);
  }

  /* Title (20) and metadata (16) fill the 44 px bar but for 4 px above and below (pinned to the
     top, so the hairline's device-pixel rounding does not move them). */
  .title-block {
    align-self: flex-start;
    margin-top: var(--s-4);
    display: flex;
    flex-direction: column;
    min-width: 0;
    flex: 1;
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
    align-self: flex-start;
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
    max-width: var(--empty-w);
  }

  .meta {
    color: var(--fg-1);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* With FFmpeg missing the disabled button lets the pointer through to the tooltip. */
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
    flex: none;
  }
</style>
