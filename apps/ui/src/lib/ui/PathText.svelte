<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A folder or file path on one line with a middle ellipsis: the root (`D:\`, `\\server\share\`)
  always shows, then as much of the middle as fits, then `\` and the last name from its first
  character. The middle gives way first (its shrink weight is far above the last name's, and it
  keeps the width of the ellipsis); only when the root, `…\` and the last name do not fit is
  the last name cut at its end. The whole path is the tooltip.
-->
<script lang="ts">
  import { fromAction } from 'svelte/attachments';
  import { pathParts } from '../path-parts';

  interface Props {
    path: string;
    /** `body` (default) or `small` type. */
    size?: 'body' | 'small';
    /** Text color: --fg-0 (default) or --fg-1. */
    muted?: boolean;
  }

  let { path, size = 'body', muted = false }: Props = $props();
  const parts = $derived(pathParts(path));

  // Squeezed to its smallest (one ellipsis wide), the middle shows a plain `…`: Chromium would
  // otherwise show a clipped first letter there. Both layers keep their size either way, so
  // switching never changes the layout.
  // Partly squeezed, the browser puts its `…` right after the last whole character that fits and
  // leaves the rest of the box empty, a gap of up to a character before the `\`. `pull` is that
  // gap; the `\` and the last name are moved left by it (a transform, so no layout changes).
  let collapsed = $state(false);
  let pull = $state(0);
  function watch(el: HTMLElement, _middle: string) {
    const size = el.firstElementChild as HTMLElement;
    const text = el.lastElementChild as HTMLElement;
    const measure = () => {
      const w = el.getBoundingClientRect().width;
      const ellipsis = size.getBoundingClientRect().width;
      const cut = text.scrollWidth > text.clientWidth;
      collapsed = w <= ellipsis + 0.5 && cut;
      pull = cut && !collapsed ? Math.max(0, text.getBoundingClientRect().right - ellipsis - fitRight(text)) : 0;
    };
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return { update: measure, destroy: () => ro.disconnect() };
  }

  /** The right edge of the longest start of the text that leaves room for an ellipsis. */
  function fitRight(text: HTMLElement): number {
    const node = text.firstChild;
    const box = text.getBoundingClientRect();
    const limit = box.right - (text.previousElementSibling as HTMLElement).getBoundingClientRect().width;
    if (!(node instanceof Text)) return box.left;
    const range = document.createRange();
    range.setStart(node, 0);
    let [lo, hi, right] = [0, node.length, box.left];
    while (lo < hi) {
      const mid = Math.ceil((lo + hi) / 2);
      range.setEnd(node, mid);
      const r = range.getBoundingClientRect().right;
      if (r <= limit + 0.01) [lo, right] = [mid, r];
      else hi = mid - 1;
    }
    return right;
  }
</script>

<span class={['path', size, { muted }]} title={path}>
  {#if parts.root}<span class="root">{parts.root}</span>{/if}{#if parts.middle}<span class={['middle', { collapsed }]} {@attach fromAction(watch, () => parts.middle)}
      ><span class="ellipsis-size" aria-hidden="true">…</span><span class="middle-text">{parts.middle}</span></span
    ><span class="sep" style:translate={pull ? `${-pull}px` : null}>\</span>{/if}<span
    class="last"
    style:translate={parts.middle && pull ? `${-pull}px` : null}>{parts.last}</span>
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
