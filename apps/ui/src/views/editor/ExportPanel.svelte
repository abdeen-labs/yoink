<!-- SPDX-License-Identifier: MPL-2.0
     Copyright Abdeen Industries -->
<!-- The export panel (ui-spec 7, 7.1): a 380 px card at the right of the editor that slides in
     once. The head; the sizes, audio and destination sections (they scroll when the window is too
     short); the action area pinned to the bottom. Plans are asked for 150 ms after the trim, the
     mix or a size changes; nothing here follows the playhead, and the progress is read only by
     the action area. -->
<script lang="ts">
  import { onDestroy, tick, untrack } from 'svelte';
  import { formatDb } from '../../lib/format';
  import { editor, GAIN_MIN_DB } from '../../lib/stores/editor.svelte';
  import { exportPanel } from '../../lib/stores/export.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import Badge from '../../lib/ui/Badge.svelte';
  import Checkbox from '../../lib/ui/Checkbox.svelte';
  import PathText from '../../lib/ui/PathText.svelte';
  import TextField from '../../lib/ui/TextField.svelte';
  import { detailLine, PRESET_ROWS, shortPlan } from '../../lib/export-presets';
  import { formatBytes } from '../../lib/format';
  import SizeTiles from '../../lib/ui/SizeTiles.svelte';
  import ExportActions from './ExportActions.svelte';

  let presets: SizeTiles | undefined = $state();

  const busy = $derived(exportPanel.busy);
  const full = $derived(exportPanel.presetId === 'full');
  const tracks = $derived(editor.open?.tracks ?? []);
  const lanes = $derived(editor.model.lanes);
  const anySolo = $derived(lanes.some((l) => l.solo));

  // What the size tiles say: the plan of each size, the full file's size, the selected size's line.
  const tileLines = $derived(PRESET_ROWS.map((r, i) => (r.id === 'full' ? exportPanel.line(i) : shortPlan(exportPanel.line(i)))));
  const fullRow = $derived(exportPanel.rows[0] ?? null);
  const fullSize = $derived(fullRow?.ok ? formatBytes(fullRow.plan.estimated_bytes, { precise: true }) : '');
  const detail = $derived.by(() => {
    const d = detailLine(exportPanel.rows[exportPanel.selectedIndex] ?? null, exportPanel.presetId, exportPanel.keepTracks);
    const size = d.bytes === null ? '' : `${d.exact ? '' : '≈ '}${formatBytes(d.bytes, { precise: true })}`;
    return { text: d.text, warn: d.warn, size };
  });

  // Opening: read the preferences, then focus the selected row.
  void exportPanel.opened().then(async () => {
    await tick();
    presets?.focusSelected();
  });
  onDestroy(() => exportPanel.closed());

  // What the plans depend on: the trim, the crop, the mix, Custom's size and the keep-tracks choice.
  $effect(() => {
    const key = JSON.stringify([
      editor.open?.clip.path ?? null,
      editor.model.trim,
      editor.model.crop,
      editor.model.lanes.map((l) => [l.gain_db, l.muted, l.solo]),
      exportPanel.customMb,
      exportPanel.keepTracks,
    ]);
    untrack(() => exportPanel.inputsChanged(key));
  });

  function trackState(i: number): string {
    const lane = lanes[i];
    const track = tracks[i];
    if (!lane || !track) return '';
    if (track.empty) return 'Silent';
    // Muted, or silenced by another lane's solo (exported as muted).
    if (lane.muted || (anySolo && !lane.solo)) return 'Muted';
    return formatDb(lane.gain_db, GAIN_MIN_DB);
  }

  function nameKeydown(e: KeyboardEvent) {
    if (e.key === 'Enter') {
      e.preventDefault();
      void exportPanel.start();
    }
  }
</script>


<aside class="panel" id="export-panel" aria-labelledby="export-title">
  <div class="head">
    <h2 class="title-s" id="export-title">Export</h2>
    <Button variant="ghost" icon="close" label="Close" shortcut="Esc" onclick={() => exportPanel.close()} />
  </div>

  <div class="scroll">
    <section class="part">
      <h3 class="caption" id="export-size-caption">Size</h3>
      <SizeTiles
        bind:this={presets}
        presetId={exportPanel.presetId}
        customMb={exportPanel.customMb}
        lines={tileLines}
        {fullSize}
        {detail}
        disabled={busy}
        labelledby="export-size-caption"
        onselect={(id) => exportPanel.select(id)}
        oncustom={(mb) => exportPanel.setCustomMb(mb)}
      />
    </section>

    <section class="part" aria-labelledby="export-audio-caption">
      <h3 class="caption" id="export-audio-caption">Audio</h3>
      <div class="lines">
        <div class="line">
          {#if full}
            <Checkbox checked={exportPanel.keepTracks} disabled={busy} onchange={(v) => exportPanel.setKeepTracks(v)}>
              Keep separate tracks
            </Checkbox>
          {:else}
            <p class="note small">Audio is mixed into a single track for compatibility.</p>
          {/if}
        </div>
        <ul class="tracks">
          {#each tracks as track, i (track.index)}
            {const state = $derived(trackState(i))}
            <li class="line track">
              <Badge track={track.role === 'other' ? i + 1 : track.role} small />
              <span class="body track-name">{track.name}</span>
              <span class={['num gain', { quiet: state === 'Muted' || state === 'Silent' }]}>{state}</span>
            </li>
          {/each}
        </ul>
      </div>
    </section>

    <section class="part" aria-labelledby="export-dest-caption">
      <h3 class="caption" id="export-dest-caption">Destination</h3>
      <div class="name-row">
        <div class="name-field">
          <TextField
            value={exportPanel.fileName}
            label="File name"
            disabled={busy}
            oninput={(e) => exportPanel.setName((e.currentTarget as HTMLInputElement).value)}
            onkeydown={nameKeydown}
          />
        </div>
        <span class="ext body">.mp4</span>
      </div>
      <div class="folder-row">
        <span class="folder"><PathText path={exportPanel.dir} size="small" muted /></span>
        <Button disabled={busy} onclick={() => void exportPanel.pickFolder()}>Change…</Button>
      </div>
      <Checkbox bind:checked={exportPanel.copyToClipboard} disabled={busy}>Copy file to clipboard when done</Checkbox>
    </section>
  </div>

  <ExportActions />
</aside>

<style>
  /* A card: 380 wide, --bg-1, radius --r-3; slides in from 24 px to the right with a fade,
     once. */
  .panel {
    display: flex;
    flex-direction: column;
    width: var(--export-w);
    flex: none;
    min-height: 0;
    border-radius: var(--r-3);
    background: var(--bg-1);
    overflow: hidden;
    animation: slide-in var(--t-panel) var(--ease);
  }

  @keyframes slide-in {
    from {
      opacity: 0;
      transform: translateX(var(--export-slide));
    }
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: var(--export-pad) var(--export-pad) 0;
    flex: none;
  }

  h2,
  h3 {
    margin: 0;
  }

  /* 12 px under the head, sections 16 apart; scrolls when the window is too short. */
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: var(--export-section-gap);
    padding: var(--export-head-gap) var(--export-pad) var(--export-pad);
  }

  .part {
    display: flex;
    flex-direction: column;
    gap: var(--export-caption-gap);
  }

  .lines,
  .tracks {
    display: flex;
    flex-direction: column;
  }

  .tracks {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  /* Every audio row is 24 high: the checkbox or the sentence, then one line per track. */
  .line {
    display: flex;
    align-items: center;
    height: var(--export-row-h);
  }

  .note {
    margin: 0;
    color: var(--fg-1);
  }

  .track {
    gap: var(--s-8);
  }

  .track-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .gain {
    flex: none;
    color: var(--fg-0);
  }

  .gain.quiet {
    color: var(--fg-2);
  }

  .name-row {
    display: flex;
    align-items: center;
    gap: var(--s-8);
  }

  .name-field {
    display: flex;
    flex: 1;
    min-width: 0;
  }

  .ext {
    flex: none;
    color: var(--fg-2);
  }

  .folder-row {
    display: flex;
    align-items: center;
    gap: var(--s-8);
  }

  /* Middle ellipsis (PathText): the root and the last folder stay. */
  .folder {
    display: flex;
    flex: 1;
    min-width: 0;
  }
</style>
