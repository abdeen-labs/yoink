<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The export panel's preset list (ui-spec 7, 7.1): one radio group of 44 px rows with the
     name, an optional tag, the planned size and the plan's second line. Up and Down move the
     selection, Home and End go to the ends; the Custom row's field selects the row when edited. -->
<script lang="ts">
  import { CUSTOM_MB_MAX, CUSTOM_MB_MIN, PRESET_ROWS } from '../../lib/export-presets';
  import { formatBytes } from '../../lib/format';
  import { exportPanel } from '../../lib/stores/export.svelte';
  import Chip from '../../lib/ui/Chip.svelte';
  import NumberField from '../../lib/ui/NumberField.svelte';

  interface Props {
    /** An export runs. */
    disabled: boolean;
    /** Id of the section's caption. */
    labelledby: string;
  }

  let { disabled, labelledby }: Props = $props();

  let rowEls: HTMLDivElement[] = $state([]);

  /** Focuses the selected row (the panel just opened). */
  export function focusSelected(): void {
    rowEls[exportPanel.selectedIndex]?.focus();
  }

  function choose(i: number, focus: boolean) {
    const def = PRESET_ROWS[i];
    if (!def || disabled) return;
    exportPanel.select(def.id);
    if (focus) rowEls[i]?.focus();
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
    // A click in the Custom field selects the row without taking the focus from the field.
    choose(i, !(e.target instanceof HTMLInputElement));
  }

  function size(i: number): string {
    const row = exportPanel.rows[i];
    return row?.ok ? formatBytes(row.plan.estimated_bytes, { precise: true }) : '';
  }
</script>

<div class="presets" role="radiogroup" aria-labelledby={labelledby} aria-disabled={disabled || undefined} tabindex="-1" {onkeydown}>
  {#each PRESET_ROWS as def, i (def.id)}
    {@const selected = exportPanel.presetId === def.id}
    {@const line = exportPanel.line(i)}
    <!-- svelte-ignore a11y_click_events_have_key_events: the group handles the arrow keys -->
    <div
      bind:this={rowEls[i]}
      class="row"
      class:selected
      class:off={disabled}
      role="radio"
      aria-checked={selected}
      aria-disabled={disabled || undefined}
      aria-labelledby="preset-{def.id}"
      aria-describedby="preset-{def.id}-plan"
      tabindex={selected && !disabled ? 0 : -1}
      onclick={(e) => onclick(e, i)}
    >
      <div class="first">
        <span class="name label" id="preset-{def.id}">{def.name}</span>
        {#if def.tag}<Chip label={def.tag} subtle {disabled} />{/if}
        {#if def.id === 'custom'}
          <span class="custom">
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
        {/if}
        <span class="size num">{line.warn ? '' : size(i)}</span>
      </div>
      <div class="plan small" class:warn={line.warn} id="preset-{def.id}-plan" title={line.warn ? line.text : undefined}>
        {line.text}
      </div>
    </div>
  {/each}
</div>

<style>
  .presets {
    display: flex;
    flex-direction: column;
  }

  .presets:focus-visible {
    outline: none;
  }

  .row {
    position: relative;
    display: flex;
    flex-direction: column;
    justify-content: center;
    min-height: var(--preset-row-h);
    padding: 0 var(--s-12);
    border-radius: var(--r-1);
    color: var(--fg-0);
  }

  /* The selected row: --bg-2 and a 2 px accent bar at its left edge. */
  .selected {
    background: var(--bg-2);
  }

  .selected::before {
    content: '';
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: var(--preset-bar-w);
    border-radius: var(--r-1) 0 0 var(--r-1);
    background: var(--accent);
  }

  .off {
    color: var(--fg-3);
  }

  .off.selected::before {
    background: var(--fg-3);
  }

  .first {
    display: flex;
    align-items: center;
    gap: var(--s-8);
    min-width: 0;
  }

  .name {
    flex: none;
    white-space: nowrap;
  }

  .custom {
    display: flex;
    width: var(--preset-custom-w);
    flex: none;
  }

  .size {
    margin-left: auto;
    flex: none;
    white-space: nowrap;
  }

  /* One line that keeps its height while plans load; a sentence of the planner may wrap. */
  .plan {
    min-height: var(--lh-small);
    color: var(--fg-1);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .plan.warn {
    color: var(--warn);
    white-space: normal;
  }

  .off .plan {
    color: var(--fg-3);
  }
</style>
