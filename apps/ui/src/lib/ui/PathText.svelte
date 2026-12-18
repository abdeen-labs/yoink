<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A folder or file path on one line with a middle ellipsis: the root (`D:\`, `\\server\share\`)
  always shows, then as much of the middle as fits, then `\` and the last name from its first
  character. The middle gives way first (its shrink weight is far above the last name's, and it
  keeps the width of the ellipsis); only when the root, `…\` and the last name do not fit is
  the last name cut at its end. The whole path is the tooltip.
-->
<script lang="ts">
  import { pathParts } from '../path-parts';

  interface Props {
    path: string;
    /** `body` (default) or `small` type. */
    size?: 'body' | 'small';
    /** Text colour: --fg-0 (default) or --fg-1. */
    muted?: boolean;
  }

  let { path, size = 'body', muted = false }: Props = $props();
  const parts = $derived(pathParts(path));

  // Squeezed to its smallest (one ellipsis wide), the middle shows a plain `…`: Chromium would
  // otherwise show a clipped first letter there. Both layers keep their size either way, so
  // switching never changes the layout.
  let collapsed = $state(false);
  function watch(el: HTMLElement) {
    const size = el.firstElementChild as HTMLElement;
    const text = el.lastElementChild as HTMLElement;
    const ro = new ResizeObserver(() => {
      const w = el.getBoundingClientRect().width;
      collapsed = w <= size.getBoundingClientRect().width + 0.5 && text.scrollWidth > text.clientWidth;
    });
    ro.observe(el);
    return { destroy: () => ro.disconnect() };
  }
</script>

<span class="path {size}" class:muted title={path}>
  {#if parts.root}<span class="root">{parts.root}</span>{/if}{#if parts.middle}<span class="middle" class:collapsed use:watch
      ><span class="ellipsis-size" aria-hidden="true">…</span><span class="middle-text">{parts.middle}</span></span
    ><span class="sep">\</span>{/if}<span class="last">{parts.last}</span>
</span>

<style>
  .path {
    display: flex;
    min-width: 0;
    color: var(--fg-0);
    white-space: nowrap;
  }

  .muted {
    color: var(--fg-1);
  }

  .root,
  .sep {
    flex: none;
  }

  /* The middle gives way first. Its two layers share one grid cell: a hidden `…` sets its
     smallest width to exactly an ellipsis, so fully squeezed it shows `…` and nothing else. */
  .middle {
    display: grid;
    flex: 0 100000 auto;
  }

  .ellipsis-size,
  .middle-text {
    grid-area: 1 / 1;
  }

  .ellipsis-size,
  .collapsed .middle-text {
    visibility: hidden;
  }

  .collapsed .ellipsis-size {
    visibility: visible;
  }

  /* Its own width, not the cell's: the watcher compares the two. */
  .ellipsis-size {
    justify-self: start;
  }

  .middle-text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .last {
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
