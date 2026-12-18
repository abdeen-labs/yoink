<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts">
  import { tick } from 'svelte';
  import { dismissable, place, restoreFocus, type Anchor, type Placement } from './floating';
  import type { MenuEntry } from './types';

  interface Props {
    open?: boolean;
    /** The opener (focus returns to it) or a point (context menus). */
    anchor: Anchor | undefined;
    placement?: Placement;
    /** Accessible name of the menu. */
    label: string;
    items: readonly MenuEntry[];
    onclose?: () => void;
  }

  let { open = $bindable(false), anchor, placement = 'bottom-start', label, items, onclose }: Props = $props();

  let el: HTMLDivElement | undefined = $state();

  function itemEls(): HTMLButtonElement[] {
    return el ? [...el.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not(:disabled)')] : [];
  }

  function close(returnFocus: boolean) {
    if (!open) return;
    open = false;
    onclose?.();
    if (returnFocus) restoreFocus(el, anchor);
  }

  async function select(entry: MenuEntry) {
    if ('separator' in entry || entry.disabled) return;
    close(true);
    await tick();
    entry.onselect();
  }

  function onkeydown(e: KeyboardEvent) {
    const list = itemEls();
    if (list.length === 0) return;
    const i = list.indexOf(document.activeElement as HTMLButtonElement);
    let next: HTMLButtonElement | undefined;
    switch (e.key) {
      case 'ArrowDown':
        next = list[(i + 1) % list.length];
        break;
      case 'ArrowUp':
        next = list[(i - 1 + list.length) % list.length];
        break;
      case 'Home':
        next = list[0];
        break;
      case 'End':
        next = list[list.length - 1];
        break;
      case 'Tab':
        e.preventDefault();
        close(true);
        return;
      default:
        if (e.key.length === 1 && /\S/.test(e.key)) {
          const k = e.key.toLowerCase();
          const start = i + 1;
          next = [...list.slice(start), ...list.slice(0, start)].find((b) =>
            (b.dataset.label ?? '').toLowerCase().startsWith(k),
          );
          if (!next) return;
        } else {
          return;
        }
    }
    e.preventDefault();
    next?.focus();
  }

  $effect(() => {
    if (!open || !el || !anchor) return;
    const node = el;
    const at = anchor;
    node.showPopover();
    const reposition = () => place(node, at, placement, 0);
    reposition();
    itemEls()[0]?.focus({ preventScroll: true });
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
  <div bind:this={el} class="menu" popover="manual" role="menu" aria-label={label} tabindex="-1" {onkeydown}>
    {#each items as entry, i (i)}
      {#if 'separator' in entry}
        <div class="separator" role="separator"></div>
      {:else}
        <button
          type="button"
          role="menuitem"
          class="item body"
          class:danger={entry.danger}
          tabindex="-1"
          disabled={entry.disabled}
          data-label={entry.label}
          aria-keyshortcuts={entry.shortcut}
          onclick={() => select(entry)}
          onpointermove={(e) => {
            if (!entry.disabled) (e.currentTarget as HTMLButtonElement).focus({ preventScroll: true });
          }}
        >
          <span class="text">{entry.label}</span>
          {#if entry.shortcut}<span class="shortcut num-s">{entry.shortcut}</span>{/if}
        </button>
      {/if}
    {/each}
  </div>
{/if}

<style>
  .menu {
    position: fixed;
    inset: auto;
    margin: 0;
    min-width: var(--menu-min-w);
    padding: var(--s-8);
    border: var(--hairline) solid var(--line-2);
    border-radius: var(--r-3);
    background: var(--bg-2);
    color: var(--fg-0);
    box-shadow: var(--shadow-float);
    opacity: 1;
    transform: none;
    transform-origin: top center;
    transition:
      opacity var(--t-panel) var(--ease),
      transform var(--t-panel) var(--ease-spring);
  }

  .menu:global([data-side='top']) {
    transform-origin: bottom center;
  }

  /* Grows from 0.96 with a fade, once, when opened. */
  @starting-style {
    .menu {
      opacity: 0;
      transform: scale(var(--grow-from));
    }
  }

  .menu:focus-visible {
    outline: none;
  }

  .item {
    display: flex;
    align-items: center;
    gap: var(--s-24);
    width: 100%;
    height: var(--h-control);
    padding: 0 var(--menu-item-pad);
    border: 0;
    border-radius: var(--r-2);
    background: transparent;
    color: var(--fg-0);
    text-align: left;
    white-space: nowrap;
  }

  .item:hover:not(:disabled),
  .item:focus-visible,
  .item:focus {
    background: var(--bg-3);
    outline: none;
  }

  /* Keyboard focus keeps the ring inside the menu. */
  .item:focus-visible {
    outline: var(--focus-width) solid var(--fg-0);
    outline-offset: calc(var(--focus-width) * -1);
  }

  .item:disabled {
    color: var(--fg-3);
  }

  .danger {
    color: var(--err);
  }

  .text {
    flex: 1;
  }

  .shortcut {
    color: var(--fg-2);
  }

  .separator {
    height: var(--hairline);
    margin: var(--s-4) calc(var(--s-8) * -1);
    background: var(--line-1);
  }
</style>
