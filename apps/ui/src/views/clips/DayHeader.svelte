<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A day header of the library grid (ui-spec 5.1): the day in title-s and, 8 px after it, the
  number of clips of that day in a pill. The day's text alone names the group (`id`); the count
  is visual, a screen reader counts the options itself. With `onselectday`, a round check after
  the count (5.5) selects the whole day, or takes it out of the selection when all of it is
  selected; it shows on hover and while several clips are selected.
-->
<script lang="ts">
  import '../../styles/tokens-clips.css';
  import Check from './Check.svelte';

  interface Props {
    label: string;
    count: number;
    /** Id of the day's text, for the group's aria-labelledby. */
    id?: string | undefined;
    /** Every clip of the day is selected. */
    allSelected?: boolean;
    /** Several clips are selected: the check shows without hover. */
    selecting?: boolean;
    onselectday?: (() => void) | undefined;
  }

  let { label, count, id, allSelected = false, selecting = false, onselectday }: Props = $props();
</script>

<div class="header">
  <span class="name title-s" {id}>{label}</span>
  <span class="count num-s" aria-hidden="true">{count}</span>
  {#if onselectday}
    <span class="check-slot" class:shown={selecting}>
      <Check on={allSelected} onclick={() => onselectday?.()} />
    </span>
  {/if}
</div>

<style>
  .header {
    display: flex;
    align-items: center;
    gap: var(--clips-day-count-gap);
    min-width: 0;
  }

  .name {
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .count {
    display: inline-flex;
    align-items: center;
    flex: none;
    height: var(--clips-pill-h);
    padding: 0 var(--clips-day-count-pad);
    border-radius: var(--r-pill);
    background: var(--bg-2);
    color: var(--fg-1);
  }

  .check-slot {
    display: flex;
    flex: none;
    opacity: 0;
    transition: opacity var(--t-fast) var(--ease);
  }

  .header:hover .check-slot,
  .check-slot.shown {
    opacity: 1;
  }
</style>
