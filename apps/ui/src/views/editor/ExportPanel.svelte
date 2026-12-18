<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The export panel (ui-spec 7, 7.1): a 380 px right column under the header with the preset
     list, the audio and destination sections and the action area pinned to the bottom. Plans
     are asked for 150 ms after the trim, the mix or a preset changes; nothing here follows the
     playhead, and the progress is read only by the action area. -->
<script lang="ts">
  import { onDestroy, tick, untrack } from 'svelte';
  import { splitForEllipsis } from '../../lib/export-presets';
  import { formatDb } from '../../lib/format';
  import { editor, GAIN_MIN_DB } from '../../lib/stores/editor.svelte';
  import { exportPanel } from '../../lib/stores/export.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import Checkbox from '../../lib/ui/Checkbox.svelte';
  import TextField from '../../lib/ui/TextField.svelte';
  import ExportActions from './ExportActions.svelte';
  import PresetList from './PresetList.svelte';

  let presets: PresetList | undefined = $state();

  const busy = $derived(exportPanel.busy);
  const full = $derived(exportPanel.presetId === 'full');
  const tracks = $derived(editor.open?.tracks ?? []);
  const lanes = $derived(editor.model.lanes);
  const anySolo = $derived(lanes.some((l) => l.solo));
  const folder = $derived(splitForEllipsis(exportPanel.dir));

  // Opening: read the preferences, then focus the selected row.
  void exportPanel.opened().then(async () => {
    await tick();
    presets?.focusSelected();
  });
  onDestroy(() => exportPanel.closed());

  // What the plans depend on: the trim, the mix, Custom's size and the keep-tracks choice.
  $effect(() => {
    const key = JSON.stringify([
      editor.open?.clip.path ?? null,
      editor.model.trim,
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
      <h3 class="caption" id="export-preset-caption">Preset</h3>
      <PresetList bind:this={presets} disabled={busy} labelledby="export-preset-caption" />
    </section>

    <section class="part" aria-labelledby="export-audio-caption">
      <h3 class="caption" id="export-audio-caption">Audio</h3>
      {#if full}
        <Checkbox checked={exportPanel.keepTracks} disabled={busy} onchange={(v) => exportPanel.setKeepTracks(v)}>
          Keep separate tracks
        </Checkbox>
        {#if !exportPanel.keepTracks}<p class="note body">Mixed to one track</p>{/if}
      {:else}
        <p class="note body">Mixed to one track so it plays everywhere.</p>
      {/if}
      <ul class="tracks">
        {#each tracks as track, i (track.index)}
          {@const state = trackState(i)}
          <li class="track">
            <span class="marker {track.role === 'other' ? 'neutral' : track.role}" aria-hidden="true"></span>
            <span class="body track-name">{track.name}</span>
            <span class="num gain" class:quiet={state === 'Muted' || state === 'Silent'}>{state}</span>
          </li>
        {/each}
      </ul>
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
        <span class="folder small" title={exportPanel.dir}>
          <span class="head-part">{folder[0]}</span><span class="tail-part">{folder[1]}</span>
        </span>
        <Button disabled={busy} onclick={() => void exportPanel.pickFolder()}>Change…</Button>
      </div>
      <Checkbox bind:checked={exportPanel.copyToClipboard} disabled={busy}>Copy the file to the clipboard when done</Checkbox>
    </section>
  </div>

  <ExportActions />
</aside>

<style>
  .panel {
    display: flex;
    flex-direction: column;
    width: var(--export-panel-w);
    height: 100%;
    min-height: 0;
    border-left: var(--hairline) solid var(--line-1);
    background: var(--bg-1);
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: var(--s-16) var(--s-16) 0;
    flex: none;
  }

  h2,
  h3 {
    margin: 0;
  }

  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: var(--s-24);
    padding: var(--s-16);
  }

  .part {
    display: flex;
    flex-direction: column;
    gap: var(--s-8);
  }

  .caption {
    color: var(--fg-1);
  }

  .note {
    margin: 0;
    color: var(--fg-1);
  }

  .tracks {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .track {
    display: flex;
    align-items: center;
    gap: var(--s-8);
  }

  .marker {
    width: var(--track-marker-w);
    height: var(--track-marker-h);
    border-radius: var(--r-1);
    background: var(--fg-2);
    flex: none;
  }

  .marker.game {
    background: var(--track-game);
  }

  .marker.comms {
    background: var(--track-comms);
  }

  .marker.mic {
    background: var(--track-mic);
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
    color: var(--fg-1);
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

  /* Middle ellipsis: the head is cut, the last two folders stay whole. */
  .folder {
    display: flex;
    flex: 1;
    min-width: 0;
    color: var(--fg-1);
    white-space: nowrap;
  }

  .head-part {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .tail-part {
    flex: none;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
