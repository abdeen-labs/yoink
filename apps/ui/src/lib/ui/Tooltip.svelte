<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The one tooltip of the window. Mount once; elements opt in with `{@attach tooltip(...)}` (tooltip-action.svelte.ts),
  which Button does for icon-only buttons.
-->
<script lang="ts">
  import Keys from './Keys.svelte';
  import { place } from './floating';
  import { tooltipState } from './tooltip-action.svelte';

  let el: HTMLDivElement | undefined = $state();

  $effect(() => {
    const anchor = tooltipState.anchor;
    // Read so a text change re-places the tooltip.
    void tooltipState.text;
    void tooltipState.shortcut;
    if (!el || !anchor) return;
    const node = el;
    if (!node.matches(':popover-open')) node.showPopover();
    place(node, anchor, 'bottom');
    return () => {
      if (node.matches(':popover-open')) node.hidePopover();
    };
  });
</script>

{#if tooltipState.anchor}
  <div bind:this={el} class="tooltip small" popover="manual" role="tooltip">
    <span>{tooltipState.text}</span>
    {#if tooltipState.shortcut}<Keys combo={tooltipState.shortcut} />{/if}
  </div>
{/if}

<style>
  .tooltip {
    position: fixed;
    inset: auto;
    margin: 0;
    display: flex;
    align-items: center;
    gap: var(--s-8);
    max-width: var(--tooltip-max-w);
    padding: var(--tooltip-pad-y) var(--tooltip-pad-x);
    border: 0;
    border-radius: var(--r-1);
    background: var(--bg-4);
    color: var(--fg-0);
    box-shadow: var(--shadow-float);
    pointer-events: none;
  }
</style>
