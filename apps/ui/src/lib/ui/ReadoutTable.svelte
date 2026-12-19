<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A two-column readout (the settings page's Performance table): `small` labels in --fg-1, `num`
  values right-aligned in a fixed-width column so a changing value never moves anything. Not a
  live region (ui-spec 12: readouts update outside ARIA live regions). The settings search (8.1)
  can hide it and mark found terms in its labels.
-->
<script lang="ts">
  import '../../styles/tokens-settings.css';
  import { highlightParts } from '../settings-search';

  interface Props {
    rows: readonly { label: string; value: string }[];
    /** Accessible name of the table. */
    label: string;
    /** Not found by the settings search. */
    hidden?: boolean;
    /** The search's terms, marked where they appear in the labels. */
    terms?: readonly string[];
  }

  let { rows, label, hidden = false, terms = [] }: Props = $props();
</script>

<table class="readout" aria-label={label} {hidden}>
  <tbody>
    {#each rows as r (r.label)}
      <tr>
        <th scope="row" class="small"
          >{#each highlightParts(r.label, terms) as part, i (i)}{#if part.hit}<mark class="hit">{part.text}</mark
              >{:else}{part.text}{/if}{/each}</th
        >
        <td class="num">{r.value}</td>
      </tr>
    {/each}
  </tbody>
</table>

<style>
  /* Its own width (label column + value column), even as a stretched flex item. */
  .readout {
    align-self: flex-start;
    border-collapse: collapse;
  }

  .readout[hidden] {
    display: none;
  }

  /* A found term (8.1), as in the settings rows. */
  .hit {
    border-radius: var(--set-hit-r);
    background: var(--set-hit-bg);
    color: inherit;
  }

  th {
    width: calc(var(--set-label-w) + var(--set-col-gap));
    padding: var(--set-readout-pad-y) var(--set-col-gap) var(--set-readout-pad-y) 0;
    color: var(--fg-1);
    font-weight: var(--fw-medium);
    text-align: left;
    vertical-align: baseline;
  }

  td {
    width: var(--set-readout-value-w);
    max-width: var(--set-readout-value-w);
    padding: var(--set-readout-pad-y) 0;
    color: var(--fg-0);
    text-align: right;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    vertical-align: baseline;
  }
</style>
