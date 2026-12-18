<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { dismissable, focusables, place, restoreFocus, type Anchor, type Placement } from './floating';

  interface Props {
    open?: boolean;
    /** The opener (focus returns to it) or a point. */
    anchor: Anchor | undefined;
    placement?: Placement;
    /** Accessible name of the dialog. */
    label: string;
    /** Move focus to the first control inside when opened. */
    autofocus?: boolean;
    onclose?: () => void;
    children: Snippet;
  }

  let {
    open = $bindable(false),
    anchor,
    placement = 'bottom-end',
    label,
    autofocus = true,
    onclose,
    children,
  }: Props = $props();

  let el: HTMLDivElement | undefined = $state();

  function close(returnFocus: boolean) {
    if (!open) return;
    open = false;
    onclose?.();
    if (returnFocus) restoreFocus(el, anchor);
  }

  $effect(() => {
    if (!open || !el || !anchor) return;
    const node = el;
    const at = anchor;
    node.showPopover();
    const reposition = () => place(node, at, placement);
    reposition();
    if (autofocus) (focusables(node)[0] ?? node).focus({ preventScroll: true });
    const cleanup = dismissable(node, at, close, reposition);
    return () => {
      cleanup();
      const hadFocus = node.contains(document.activeElement);
      if (node.matches(':popover-open')) node.hidePopover();
      if (hadFocus) restoreFocus(undefined, at);
    };
  });
</script>

{#if open}
  <div bind:this={el} class="popover" popover="manual" role="dialog" aria-label={label} tabindex="-1">
    {@render children()}
  </div>
{/if}

<style>
  .popover {
    position: fixed;
    inset: auto;
    margin: 0;
    padding: var(--s-4);
    border: var(--hairline) solid var(--line-2);
    border-radius: var(--r-2);
    background: var(--bg-1);
    color: var(--fg-0);
    box-shadow: var(--shadow-popover);
    overflow: visible;
    opacity: 1;
    transition: opacity var(--t-panel) var(--ease);
  }

  @starting-style {
    .popover {
      opacity: 0;
    }
  }

  .popover:focus-visible {
    outline: none;
  }
</style>
