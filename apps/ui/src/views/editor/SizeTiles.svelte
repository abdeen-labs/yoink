<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The export panel's sizes (ui-spec 7, 7.1): one radio group drawn as tiles in three columns
     (Full quality across all three, then 10 MB, 20 MB, 50 MB, 100 MB, 1 GB and Custom), with
     the stickers on 20 MB and 50 MB, and the detail line of the selected size under the grid.
     The arrow keys move through the tiles in reading order, Home and End go to the ends; the
     Custom tile's field selects the tile when edited. -->
<script lang="ts">
  import { CUSTOM_MB_MAX, CUSTOM_MB_MIN, detailLine, PRESET_ROWS, shortPlan, type PresetId } from '../../lib/export-presets';
  import { formatBytes } from '../../lib/format';
  import { exportPanel } from '../../lib/stores/export.svelte';
  import NumberField from '../../lib/ui/NumberField.svelte';
  import Sticker from '../../lib/ui/Sticker.svelte';

  interface Props {
    /** An export runs. */
    disabled: boolean;
    /** Id of the section's caption. */
    labelledby: string;
  }

  let { disabled, labelledby }: Props = $props();

  const STICKERS: Partial<Record<PresetId, { color: string; turn: string }>> = {
    '20mb': { color: 'var(--candy-1)', turn: 'var(--sticker-discord-turn)' },
    '50mb': { color: 'var(--candy-4)', turn: 'var(--sticker-nitro-turn)' },
  };

  let tileEls: HTMLDivElement[] = $state([]);

  /** Focuses the selected tile (the panel just opened). */
  export function focusSelected(): void {
    tileEls[exportPanel.selectedIndex]?.focus();
  }

  function choose(i: number, focus: boolean) {
    const def = PRESET_ROWS[i];
    if (!def || disabled) return;
    exportPanel.select(def.id);
    if (focus) tileEls[i]?.focus();
  }

  function onkeydown(e: KeyboardEvent) {
    // The Custom field steps its own value with the arrow keys.
    if (disabled || e.target instanceof HTMLInputElement || e.altKey || e.ctrlKey || e.metaKey) return;
    const i = exportPanel.selectedIndex;
    const last = PRESET_ROWS.length - 1;
    const next: Record<string, number> = {
      ArrowDown: Math.min(last, i + 1),
      ArrowRight: Math.min(last, i + 1),
      ArrowUp: Math.max(0, i - 1),
      ArrowLeft: Math.max(0, i - 1),
      Home: 0,
      End: last,
    };
    const to = next[e.key];
    if (to !== undefined) {
      e.preventDefault();
      choose(to, true);
    } else if (e.key === ' ' || e.key === 'Enter') {
      // Selection follows focus already; the keys must not reach the editor (play/pause).
      e.preventDefault();
    }
  }

  function onclick(e: MouseEvent, i: number) {
    // A click in the Custom field selects the tile without taking the focus from the field.
    choose(i, !(e.target instanceof HTMLInputElement));
  }

  const fullRow = $derived(exportPanel.rows[0] ?? null);
  const fullSize = $derived(fullRow?.ok ? formatBytes(fullRow.plan.estimated_bytes, { precise: true }) : '');
  const detail = $derived(
    detailLine(exportPanel.rows[exportPanel.selectedIndex] ?? null, exportPanel.presetId, exportPanel.keepTracks),
  );
  const detailSize = $derived(
    detail.bytes === null ? '' : `${detail.exact ? '' : '≈ '}${formatBytes(detail.bytes, { precise: true })}`,
  );
</script>

<div class="sizes">
  <div class="tiles" role="radiogroup" aria-labelledby={labelledby} aria-disabled={disabled || undefined} tabindex="-1" {onkeydown}>
    {#each PRESET_ROWS as def, i (def.id)}
      {@const selected = exportPanel.presetId === def.id}
      {@const line = def.id === 'full' ? exportPanel.line(i) : shortPlan(exportPanel.line(i))}
      {@const sticker = STICKERS[def.id]}
      <!-- svelte-ignore a11y_click_events_have_key_events: the group handles the arrow keys -->
      <div
        bind:this={tileEls[i]}
        class="tile"
        class:full={def.id === 'full'}
        class:custom={def.id === 'custom'}
        class:selected
        class:off={disabled}
        role="radio"
        aria-checked={selected}
        aria-disabled={disabled || undefined}
        aria-labelledby={sticker && def.tag ? `size-${def.id} size-${def.id}-sticker` : `size-${def.id}`}
        aria-describedby={def.id === 'custom' ? undefined : `size-${def.id}-plan`}
        tabindex={selected && !disabled ? 0 : -1}
        onclick={(e) => onclick(e, i)}
      >
        <div class="lines">
          <span class="name label" id="size-{def.id}">{def.name}</span>
          {#if def.id === 'custom'}
            <span class="field">
              <NumberField
                compact
                value={exportPanel.customMb}
                min={CUSTOM_MB_MIN}
                max={CUSTOM_MB_MAX}
                step={1}
                fineStep={1}
                decimals={0}
                unit="MB"
                label="Custom size in megabytes"
                {disabled}
                onchange={(v) => exportPanel.setCustomMb(v)}
              />
            </span>
          {:else}
            <span class="plan small" class:warn={line.warn} id="size-{def.id}-plan">{line.text}</span>
          {/if}
        </div>
        {#if def.id === 'full'}<span class="size num">{fullSize}</span>{/if}
        {#if sticker && def.tag}
          <span class="sticker" id="size-{def.id}-sticker"><Sticker text={def.tag} color={sticker.color} turn={sticker.turn} /></span>
        {/if}
      </div>
    {/each}
  </div>

  <!-- Always 32 px high, so nothing below moves. -->
  <div class="detail">
    <span class="what small" class:warn={detail.warn}>{detail.text}</span>
    {#if detailSize}<span class="est num">{detailSize}</span>{/if}
  </div>
</div>

<style>
  .sizes {
    display: flex;
    flex-direction: column;
    gap: var(--export-detail-gap);
  }

  /* Three columns, 8 apart. */
  .tiles {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--export-tile-gap);
  }

  .tiles:focus-visible {
    outline: none;
  }

  /* A tile: 52 high, --bg-2, radius --r-2, padding 8 12, hover --bg-3. */
  .tile {
    position: relative;
    display: flex;
    align-items: center;
    gap: var(--s-8);
    min-width: 0;
    height: var(--export-tile-h);
    padding: var(--export-tile-pad-y) var(--export-tile-pad-x);
    border-radius: var(--r-2);
    background: var(--bg-2);
    color: var(--fg-0);
    cursor: pointer;
    transition: background-color var(--t-fast) var(--ease);
  }

  .tile:hover:not(.off) {
    background: var(--bg-3);
  }

  /* Selected: --accent-soft and a 2 px --accent ring inside the edge. */
  .tile.selected {
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 var(--export-tile-ring) var(--accent);
  }

  .full {
    grid-column: 1 / -1;
  }

  /* Custom: the name (20) and the 22 px field fill the tile, centered in its height. */
  .custom {
    padding-block: calc((var(--export-tile-h) - var(--lh-label) - var(--h-compact)) / 2);
  }

  .lines {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
  }

  .name {
    --rond: var(--rond-round);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .plan {
    min-height: var(--lh-small);
    color: var(--fg-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .plan.warn {
    color: var(--warn);
  }

  .field {
    display: flex;
    width: var(--export-custom-w);
  }

  .size {
    flex: none;
    white-space: nowrap;
  }

  /* On the tile's top-right corner: 6 px above it and 4 px past its right edge. */
  .sticker {
    position: absolute;
    top: calc(var(--export-sticker-up) * -1);
    right: calc(var(--export-sticker-out) * -1);
    display: flex;
    pointer-events: none;
  }

  /* An export runs: everything in --fg-3, the accent stays off. */
  .off {
    color: var(--fg-3);
    cursor: default;
  }

  .off .plan,
  .off .plan.warn {
    color: var(--fg-3);
  }

  .off.selected {
    background: var(--bg-3);
    box-shadow: inset 0 0 0 var(--export-tile-ring) var(--fg-3);
  }

  .detail {
    display: flex;
    align-items: center;
    gap: var(--s-8);
    height: var(--export-detail-h);
  }

  .what {
    flex: 1;
    min-width: 0;
    color: var(--fg-1);
    overflow: hidden;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }

  .what.warn {
    color: var(--warn);
  }

  .est {
    flex: none;
    font-weight: var(--fw-bold);
    white-space: nowrap;
  }
</style>
