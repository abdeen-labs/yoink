<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  Exporting several clips (ui-spec 5.5): the content of the popover that the selection bar's
  Export… opens, laid out like the editor's export panel (7) at its width. The sizes as tiles,
  with what each means for all the clips; the audio line; a note on clips with saved edits and
  on files that cannot be read; the folder and the clipboard choice; and the action, which names
  how many clips will be exported. File names follow the clips' names (`<clip> 20MB`), as in the
  editor.
-->
<script lang="ts">
  import { onDestroy, tick, untrack } from 'svelte';
  import type { ClipEntry } from '../../lib/api';
  import { detailLine, editedNote, exportLabel, tileLine, unreadableNote } from '../../lib/batch-export';
  import { PRESET_ROWS } from '../../lib/export-presets';
  import { formatBytes } from '../../lib/format';
  import { batchExport } from '../../lib/stores/batch-export.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import Checkbox from '../../lib/ui/Checkbox.svelte';
  import PathText from '../../lib/ui/PathText.svelte';
  import SizeTiles from '../../lib/ui/SizeTiles.svelte';

  interface Props {
    /** The selected clips, in grid order (read when the popover opens). */
    chosen: ClipEntry[];
    /** The export starts: the popover closes. */
    onstart: () => void;
    /** A message for the library's toolbar (the folder dialog failed). */
    onerror: (message: string) => void;
  }

  let { chosen, onstart, onerror }: Props = $props();

  let tiles: SizeTiles | undefined = $state();

  const count = $derived(batchExport.clips.length);
  const summaries = $derived(PRESET_ROWS.map((_, i) => batchExport.summary(i)));
  const selected = $derived(batchExport.summary(batchExport.selectedIndex));
  const lines = $derived(PRESET_ROWS.map((r, i) => tileLine(summaries[i] ?? selected, r.id)));
  const fullSize = $derived.by(() => {
    const s = summaries[0];
    return s && s.pending === 0 && s.fit > 0 ? formatBytes(s.bytes, { precise: true }) : '';
  });
  const sizeName = $derived.by(() => {
    if (batchExport.presetId === 'custom') return `${batchExport.customMb} MB`;
    return PRESET_ROWS[batchExport.selectedIndex]?.name ?? '';
  });
  const detail = $derived.by(() => {
    if (batchExport.planError) return { text: batchExport.planError, warn: true, size: '' };
    const d = detailLine(selected, batchExport.presetId, sizeName);
    return { text: d.text, warn: d.warn, size: d.bytes === null ? '' : `≈ ${formatBytes(d.bytes, { precise: true })}` };
  });
  const full = $derived(batchExport.presetId === 'full');
  const notes = $derived([editedNote(batchExport.edited), unreadableNote(batchExport.unreadable)].filter((n) => n !== ''));

  // Opening: read the preferences, then focus the selected tile; the clips are planned meanwhile.
  void batchExport.prepare(untrack(() => chosen)).then(async () => {
    await tick();
    tiles?.focusSelected();
  });
  onDestroy(() => batchExport.closed());

  async function pickFolder() {
    const message = await batchExport.pickFolder();
    if (message) onerror(message);
  }
</script>

<div class="form">
  <h2 class="title-s">{count === 1 ? 'Export 1 clip' : `Export ${count} clips`}</h2>

  <div class="scroll">
    <section class="part">
      <h3 class="caption" id="batch-size-caption">Size</h3>
      <SizeTiles
        bind:this={tiles}
        presetId={batchExport.presetId}
        customMb={batchExport.customMb}
        {lines}
        {fullSize}
        {detail}
        disabled={false}
        labelledby="batch-size-caption"
        idPrefix="batch-size"
        onselect={(id) => batchExport.select(id)}
        oncustom={(mb) => batchExport.setCustomMb(mb)}
      />
    </section>

    <section class="part" aria-labelledby="batch-audio-caption">
      <h3 class="caption" id="batch-audio-caption">Audio</h3>
      <div class="line">
        {#if full}
          <Checkbox checked={batchExport.keepTracks} onchange={(v) => batchExport.setKeepTracks(v)}>Keep separate tracks</Checkbox>
        {:else}
          <p class="note small">Audio is mixed into a single track for compatibility.</p>
        {/if}
      </div>
      {#each notes as note (note)}
        <p class="note small">{note}</p>
      {/each}
    </section>

    <section class="part" aria-labelledby="batch-dest-caption">
      <h3 class="caption" id="batch-dest-caption">Destination</h3>
      <div class="folder-row">
        <span class="folder"><PathText path={batchExport.dir} size="small" muted /></span>
        <Button onclick={() => void pickFolder()}>Change…</Button>
      </div>
      <Checkbox bind:checked={batchExport.copyToClipboard}>Copy files to clipboard when done</Checkbox>
    </section>
  </div>

  <div class="action">
    <Button
      variant="primary"
      large
      icon="sparkle"
      disabled={!batchExport.canStart}
      onclick={() => {
        onstart();
        void batchExport.start();
      }}
    >
      {exportLabel(selected.pending === 0 ? selected.fit : 0)}
    </Button>
  </div>
</div>

<style>
  /* The editor's export panel at its width (7): padding 16 (8 of it the popover's own), sections
     16 apart, the action at the bottom. In a short window the sections scroll. */
  .form {
    display: flex;
    flex-direction: column;
    gap: var(--export-section-gap);
    width: calc(var(--export-w) - 2 * var(--export-pad));
    max-height: var(--clips-export-max-h);
    padding: var(--s-8);
    box-sizing: content-box;
  }

  h2,
  h3,
  p {
    margin: 0;
  }

  /* The stickers stand out of their tiles (tilted, a little more than --export-sticker-out): the
     scroll area reaches into the form's padding on each side, so they are not cut off and make
     no sideways scrolling. */
  .scroll {
    display: flex;
    flex-direction: column;
    gap: var(--export-section-gap);
    min-height: 0;
    overflow-y: auto;
    padding-inline: var(--s-8);
    margin-inline: calc(var(--s-8) * -1);
  }

  .part {
    display: flex;
    flex-direction: column;
    gap: var(--export-caption-gap);
  }

  .line {
    display: flex;
    align-items: center;
    min-height: var(--export-row-h);
  }

  .note {
    color: var(--fg-1);
  }

  .folder-row {
    display: flex;
    align-items: center;
    gap: var(--s-8);
  }

  .folder {
    display: flex;
    flex: 1;
    min-width: 0;
  }

  .action :global(.btn) {
    width: 100%;
  }
</style>
