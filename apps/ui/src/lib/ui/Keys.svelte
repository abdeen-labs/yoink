<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts">
  import Keycap from './Keycap.svelte';
  import { splitCombo } from './keys';

  interface Props {
    /** A combination such as `Alt+F8`. Rendered as keycaps separated by a thin space. */
    combo: string;
  }

  let { combo }: Props = $props();
  const keys = $derived(splitCombo(combo));
</script>

<kbd class="keys" aria-label={combo}>
  {#each keys as key, i (i)}{#if i > 0}<span class="gap" aria-hidden="true">&#8201;</span>{/if}<Keycap {key} />{/each}
</kbd>

<style>
  .keys {
    display: inline-flex;
    align-items: center;
    white-space: nowrap;
  }
</style>
