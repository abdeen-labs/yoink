<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A two-column readout (the settings page's Performance table): `small` labels in --fg-1, `num`
  values right-aligned in a fixed-width column so a changing value never moves anything. Not a
  live region (ui-spec 12: readouts update outside ARIA live regions).
-->
<script lang="ts">
  import '../../styles/tokens-settings.css';

  interface Props {
    rows: readonly { label: string; value: string }[];
    /** Accessible name of the table. */
    label: string;
  }

  let { rows, label }: Props = $props();
</script>

<table class="readout" aria-label={label}>
  <tbody>
    {#each rows as r (r.label)}
      <tr>
        <th scope="row" class="small">{r.label}</th>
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
