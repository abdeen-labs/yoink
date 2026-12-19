<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A card that opens over the window (ui-spec 3, Card): a title, a Close button and a body that
  scrolls when it is taller than the window allows. It is a native modal dialog, so the window
  behind it is dimmed and out of reach, focus stays inside, and Escape closes it; a click beside
  the card closes it too. Opening it moves nothing in the view underneath.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import Button from './Button.svelte';

  interface Props {
    open: boolean;
    title: string;
    /** The card closed itself (Escape, Close, a click beside it): the owner sets `open` false. */
    onclose: () => void;
    children: Snippet;
  }

  let { open, title, onclose, children }: Props = $props();

  let el: HTMLDialogElement | undefined = $state();
  const uid = $props.id();
  const titleId = `card-title-${uid}`;

  $effect(() => {
    if (!el) return;
    if (open && !el.open) el.showModal();
    else if (!open && el.open) el.close();
  });

  // Keys pressed in the card are the card's: the view underneath has shortcuts on the window
  // (Escape leaves the editor, Space plays) that must not also fire.
  function onkeydown(e: KeyboardEvent) {
    e.stopPropagation();
  }

  // The dialog element itself is only hit beside the card: on the backdrop.
  function onclick(e: MouseEvent) {
    if (e.target === el) el?.close();
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog bind:this={el} class="card" aria-labelledby={titleId} {onclose} {onclick} {onkeydown}>
  {#if open}
    <div class="box">
      <header class="head">
        <h2 class="title title-s" id={titleId}>{title}</h2>
        <Button variant="ghost" compact icon="close" label="Close" onclick={() => el?.close()} />
      </header>
      <div class="content">{@render children()}</div>
    </div>
  {/if}
</dialog>

<style>
  .card {
    width: min(var(--card-w), calc(100vw - 2 * var(--s-16)));
    max-height: min(var(--card-max-h), calc(100vh - 2 * var(--s-16)));
    margin: auto;
    padding: 0;
    border: var(--hairline) solid var(--line-2);
    border-radius: var(--r-3);
    background: var(--bg-2);
    color: var(--fg-0);
    box-shadow: var(--shadow-float);
    overflow: hidden;
    opacity: 1;
    transform: none;
    transition:
      opacity var(--t-panel) var(--ease),
      transform var(--t-panel) var(--ease-spring);
  }

  .card::backdrop {
    background: var(--scrim);
  }

  /* Grows from 0.96 with a fade, once, when opened (like a popover). */
  @starting-style {
    .card[open] {
      opacity: 0;
      transform: scale(var(--grow-from));
    }
  }

  .card:focus-visible {
    outline: none;
  }

  .box {
    display: flex;
    flex-direction: column;
    max-height: inherit;
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--s-12);
    flex: none;
    padding: var(--s-12) var(--s-12) var(--s-8) var(--s-16);
  }

  .title {
    margin: 0;
    min-width: 0;
  }

  .content {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    padding: 0 var(--s-16) var(--s-16);
  }
</style>
