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
    /** Tab and Shift+Tab cycle inside the popover instead of leaving it (a form in a popover). */
    trap?: boolean;
    onclose?: () => void;
    children: Snippet;
  }

  let {
    open = $bindable(false),
    anchor,
    placement = 'bottom-end',
    label,
    autofocus = true,
    trap = false,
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
    const onTab = (e: KeyboardEvent) => {
      if (!trap || e.key !== 'Tab') return;
      const list = focusables(node);
      const first = list[0];
      const last = list[list.length - 1];
      if (!first || !last) return;
      const active = document.activeElement;
      if (e.shiftKey && (active === first || active === node)) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && active === last) {
        e.preventDefault();
        first.focus();
      }
    };
    node.addEventListener('keydown', onTab);
    return () => {
      cleanup();
      node.removeEventListener('keydown', onTab);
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
    padding: var(--s-8);
    border: var(--hairline) solid var(--line-2);
    border-radius: var(--r-3);
    background: var(--bg-2);
    color: var(--fg-0);
    box-shadow: var(--shadow-float);
    overflow: visible;
    opacity: 1;
    transform: none;
    transform-origin: top center;
    transition:
      opacity var(--t-panel) var(--ease),
      transform var(--t-panel) var(--ease-spring);
  }

  .popover:global([data-side='top']) {
    transform-origin: bottom center;
  }

  /* Grows from 0.96 with a fade, once, when opened. */
  @starting-style {
    .popover {
      opacity: 0;
      transform: scale(var(--grow-from));
    }
  }

  .popover:focus-visible {
    outline: none;
  }
</style>
