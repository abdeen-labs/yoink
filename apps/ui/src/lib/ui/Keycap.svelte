<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts">
  interface Props {
    /** The key's label, such as `Alt` or `F8`. */
    key: string;
  }

  let { key }: Props = $props();
</script>

<kbd class="keycap num-s">{key}</kbd>

<style>
  .keycap {
    --rond: var(--rond-round);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    box-sizing: border-box;
    height: var(--keycap-h);
    min-width: var(--keycap-min-w);
    padding: 0 var(--keycap-pad);
    border-radius: var(--r-1);
    background: var(--bg-2);
    border: var(--hairline) solid var(--line-2);
    box-shadow: var(--lip);
    color: inherit;
    font-weight: var(--fw-bold);
    white-space: nowrap;
    vertical-align: middle;
  }
</style>
