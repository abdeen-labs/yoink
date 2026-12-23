<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The Quality choice of Settings, Video (ui-spec 8.1): one radio group drawn as tiles beside each
  other, each with a plain name and what it stands for. No tile is on while the picture settings
  match none of them. The arrow keys move through the tiles, Home and End go to the ends.
-->
<script lang="ts">
  import '../../styles/tokens-settings.css';
  import type { QualityTile, QualityId } from '../../lib/settings-format';

  interface Props {
    tiles: readonly QualityTile[];
    value: QualityId | null;
    label: string;
    disabled?: boolean;
    onchange: (tile: QualityTile) => void;
  }

  let { tiles, value, label, disabled = false, onchange }: Props = $props();

  let els: HTMLButtonElement[] = $state([]);
  const current = $derived(tiles.findIndex((t) => t.id === value));

  function choose(i: number, focus: boolean) {
    const tile = tiles[i];
    if (!tile || disabled) return;
    if (focus) els[i]?.focus();
    if (i !== current) onchange(tile);
  }

  function onkeydown(e: KeyboardEvent) {
    const last = tiles.length - 1;
    const at = els.findIndex((el) => el === document.activeElement);
    const next: Record<string, number> = {
      ArrowLeft: at <= 0 ? last : at - 1,
      ArrowUp: at <= 0 ? last : at - 1,
      ArrowRight: at >= last ? 0 : at + 1,
      ArrowDown: at >= last ? 0 : at + 1,
      Home: 0,
      End: last,
    };
    const to = next[e.key];
    if (to === undefined) return;
    e.preventDefault();
    choose(to, true);
  }
</script>

<div class="tiles" role="radiogroup" aria-label={label} aria-disabled={disabled || undefined} tabindex="-1" {onkeydown}>
  {#each tiles as t, i (t.id)}
    <button
      bind:this={els[i]}
      type="button"
      role="radio"
      class="tile"
      aria-checked={i === current}
      tabindex={i === Math.max(0, current) ? 0 : -1}
      {disabled}
      onclick={() => choose(i, false)}
    >
      <span class="label">{t.name}</span>
      <span class="small what">{t.text}</span>
    </button>
  {/each}
</div>

<style>
  .tiles {
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: minmax(0, 1fr);
    gap: var(--export-tile-gap);
    width: 100%;
  }

  .tiles:focus-visible {
    outline: none;
  }

  /* Like the export sizes (7): --bg-2, and the accent's soft fill and ring when on. */
  .tile {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    min-width: 0;
    padding: var(--set-tile-pad-y) var(--set-tile-pad-x);
    border: 0;
    border-radius: var(--r-2);
    background: var(--bg-2);
    color: var(--fg-0);
    text-align: left;
    transition: background-color var(--t-fast) var(--ease);
  }

  .tile:hover:not(:disabled) {
    background: var(--bg-3);
  }

  .tile[aria-checked='true'] {
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 var(--export-tile-ring) var(--accent);
  }

  .what {
    color: var(--fg-1);
    white-space: nowrap;
  }

  .tile:disabled,
  .tile:disabled .what {
    color: var(--fg-3);
  }

  .tile[aria-checked='true']:disabled {
    background: var(--bg-3);
    box-shadow: inset 0 0 0 var(--export-tile-ring) var(--fg-3);
  }
</style>
