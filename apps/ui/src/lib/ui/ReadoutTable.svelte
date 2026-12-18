<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A two-column readout (the settings page's Performance table): `small` labels in --fg-1, `num`
  values right-aligned in a fixed-width column so a changing value never moves anything. Not a
  live region (ui-spec 12: readouts update outside ARIA live regions).
-->
<script lang="ts">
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
  .readout {
    border-collapse: collapse;
  }

  th {
    width: calc(var(--settings-label-w) + var(--s-16));
    padding: var(--s-4) var(--s-16) var(--s-4) 0;
    color: var(--fg-1);
    font-weight: var(--fw-regular);
    text-align: left;
    vertical-align: baseline;
  }

  td {
    width: var(--readout-value-w);
    max-width: var(--readout-value-w);
    padding: var(--s-4) 0;
    color: var(--fg-0);
    text-align: right;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    vertical-align: baseline;
  }
</style>
