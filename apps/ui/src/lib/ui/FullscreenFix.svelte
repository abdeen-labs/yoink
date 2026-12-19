<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  What to try when a game in exclusive fullscreen keeps its picture from Windows (D-59, ui-spec
  3, "Fullscreen fix"): why it happens, the steps and a caution, from lib/fullscreen.ts. It is
  the content of the card that "How to fix" opens from the status popover, the editor notice and
  Settings, Recording. Nothing here opens a page or another program.
-->
<script lang="ts">
  import { FIX_CAUTION, FIX_STEPS, FIX_WHAT } from '../fullscreen';
</script>

<div class="steps small">
  {#each FIX_WHAT as line (line)}
    <p>{line}</p>
  {/each}
  <p class="lead label">What to try</p>
  <ol>
    {#each FIX_STEPS as step (step)}
      <li>{step}</li>
    {/each}
  </ol>
  <p class="caution">{FIX_CAUTION}</p>
</div>

<style>
  .steps {
    display: flex;
    flex-direction: column;
    gap: var(--s-8);
    color: var(--fg-1);
    overflow-wrap: anywhere;
  }

  p {
    margin: 0;
  }

  .lead {
    color: var(--fg-0);
  }

  ol {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    margin: 0;
    padding-left: var(--s-16);
    /* The base styles take list markers away; these steps are numbered. */
    list-style: decimal outside;
  }

  li::marker {
    color: var(--fg-2);
    font-variant-numeric: tabular-nums;
  }

  .caution {
    color: var(--fg-2);
  }
</style>
