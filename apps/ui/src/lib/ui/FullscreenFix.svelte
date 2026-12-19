<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  What to try when a game in exclusive fullscreen keeps its picture from Windows (D-59, ui-spec
  3, "Fullscreen fix"): a quiet "How to fix" control that expands the steps in place. The same
  component, and so the same text (lib/fullscreen.ts), in the status popover, the editor notice
  and Settings, Recording. Nothing here opens a page or another program.
-->
<script lang="ts">
  import { FIX_CAUTION, FIX_STEPS, FIX_WHAT, fixToggleLabel } from '../fullscreen';
  import Button from './Button.svelte';

  interface Props {
    /** The steps are shown. */
    open?: boolean;
    /** Show the component's own toggle (false when another control, like a notice's action, toggles it). */
    toggle?: boolean;
  }

  let { open = $bindable(false), toggle = true }: Props = $props();
  const uid = $props.id();
  const id = `fullscreen-fix-${uid}`;
</script>

<div class="fix">
  {#if toggle}
    <span class="toggle">
      <Button variant="ghost" icon="chevron-down" aria-expanded={open} aria-controls={id} onclick={() => (open = !open)}>
        {fixToggleLabel(open)}
      </Button>
    </span>
  {/if}
  {#if open}
    <div class="steps small" {id}>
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
  {/if}
</div>

<style>
  .fix {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    min-width: 0;
  }

  .toggle {
    display: flex;
    /* The ghost button's text lines up with the text around it. */
    margin-left: calc(var(--s-8) * -1);
  }

  .toggle :global([aria-expanded='true'] svg) {
    transform: rotate(180deg);
  }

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
