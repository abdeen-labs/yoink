<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  One clip in the library grid (ui-spec 5.2): thumbnail with the duration pill, title, and the
  game dot with the time and size line. Hovering a clip with a cached filmstrip scrubs through
  it. The round check at the top right (5.5) shows on hover, on a selected clip and on every clip
  while any is selected; the round Share at the bottom left (5.6) shows on hover. Selection,
  keyboard and menus belong to the grid (Clips.svelte); this cell only reports pointer events.
-->
<script lang="ts">
  import '../../styles/tokens-clips.css';
  import { onDestroy, tick } from 'svelte';
  import { backend, type ClipEntry, type FilmstripInfo } from '../../lib/api';
  import { bytesWords, durationWords, formatBytes, formatClock, formatDuration } from '../../lib/format';
  import { FROZEN_BADGE, FROZEN_BADGE_TIP, showFrozenBadge } from '../../lib/fullscreen';
  import GameDot from '../../lib/ui/GameDot.svelte';
  import Spark from '../../lib/ui/Spark.svelte';
  import Icon from '../../lib/ui/Icon.svelte';
  import { SHARE_TIP } from '../../lib/share';
  import Check from './Check.svelte';
  import TextField from '../../lib/ui/TextField.svelte';
  import { tokenMs } from '../../lib/ui/tokens';
  import { tooltip } from '../../lib/ui/tooltip-action.svelte';

  interface Props {
    clip: ClipEntry;
    /** URL of the thumbnail, once there is one. */
    thumb?: string | undefined;
    /** The cached filmstrip; hovering scrubs through it. */
    strip?: FilmstripInfo | undefined;
    /** No thumbnail can be made (FFmpeg missing): a sparkle stands in for it. */
    noThumb?: boolean;
    selected?: boolean;
    /** Some clip is selected: the check shows on every clip. */
    selecting?: boolean;
    /** Holds the grid's roving tab stop. */
    tabStop?: boolean;
    renaming?: boolean;
    /** Why the last rename failed, shown under the field. */
    renameError?: string | null;
    id?: string | undefined;
    /** Gallery only: forced visual state (`hover`, `focus`). */
    demo?: string | undefined;
    /** Registers the cell for a lazy thumbnail; returns the unregister function. */
    onnear?: ((el: HTMLElement) => () => void) | undefined;
    /** The pointer rested on the cell (ui-spec 5.4: make a filmstrip). */
    onrest?: (() => void) | undefined;
    onclick?: ((e: MouseEvent) => void) | undefined;
    oncontextmenu?: ((e: MouseEvent) => void) | undefined;
    /** The check was clicked: the clip joins the selection or leaves it. */
    oncheck?: (() => void) | undefined;
    /** Share on the thumbnail was clicked. */
    onshare?: (() => void) | undefined;
    onfocus?: (() => void) | undefined;
    onrenamecommit?: ((name: string) => void) | undefined;
    onrenamecancel?: (() => void) | undefined;
    el?: HTMLElement | undefined;
  }

  let {
    clip,
    thumb,
    strip,
    noThumb = false,
    selected = false,
    selecting = false,
    tabStop = false,
    renaming = false,
    renameError = null,
    id,
    demo,
    onnear,
    onrest,
    onclick,
    oncontextmenu,
    oncheck,
    onshare,
    onfocus,
    onrenamecommit,
    onrenamecancel,
    el = $bindable(),
  }: Props = $props();

  const time = $derived(formatClock(clip.created_ms));
  const size = $derived(formatBytes(clip.bytes));
  const meta = $derived(
    clip.custom_name ? `${clip.game ?? 'Desktop'} · ${time} · ${size}` : `${time} · ${size}`,
  );
  /** A clip without a thumbnail shows a sparkle (5.2); one still loading shows --bg-1 only. */
  /** The picture stands still in part of the clip (D-59). */
  const frozen = $derived(showFrozenBadge(clip));
  const placeholder = $derived(!thumb && (!clip.readable || noThumb));
  const accessibleName = $derived(
    clip.readable
      ? [
          clip.title,
          clip.custom_name ? (clip.game ?? 'Desktop') : null,
          time,
          durationWords(clip.duration_s),
          bytesWords(clip.bytes),
          frozen ? FROZEN_BADGE : null,
        ]
          .filter((x) => x !== null)
          .join(', ')
      : `${clip.title}, Unreadable`,
  );

  // Lazy thumbnail: only cells without one register.
  $effect(() => {
    if (!el || thumb || !clip.readable || !onnear) return;
    return onnear(el);
  });

  // Rename field: the file name without its extension, selected.
  let renameValue = $state('');
  let renameInput: HTMLInputElement | undefined = $state();
  $effect(() => {
    if (!renaming) return;
    const dot = clip.file_name.lastIndexOf('.');
    renameValue = dot > 0 ? clip.file_name.slice(0, dot) : clip.file_name;
    // The gallery shows the state without taking focus.
    if (demo !== undefined) return;
    void tick().then(() => {
      renameInput?.focus();
      renameInput?.select();
    });
  });

  function onRenameKey(e: KeyboardEvent) {
    if (e.key === 'Enter') {
      e.preventDefault();
      e.stopPropagation();
      onrenamecommit?.(renameValue);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      onrenamecancel?.();
    } else {
      // Keys typed into the field are not grid shortcuts.
      e.stopPropagation();
    }
  }

  // Hover scrub (5.2): the strip layer and the position line are written directly, per move.
  let thumbEl: HTMLDivElement | undefined = $state();
  let stripEl: HTMLDivElement | undefined = $state();
  let lineEl: HTMLDivElement | undefined = $state();
  let scrubbing = $state(false);
  // Only a hovered cell turns its filmstrip into a URL.
  const stripUrl = $derived(scrubbing && strip ? backend.fileUrl(strip.path) : undefined);
  let restTimer: ReturnType<typeof setTimeout> | null = null;
  let hoverRect: { left: number; width: number; height: number } | null = null;

  function clearRest() {
    if (restTimer !== null) clearTimeout(restTimer);
    restTimer = null;
  }

  function onEnter(e: PointerEvent) {
    if (strip) {
      scrubbing = true;
      const r = thumbEl?.getBoundingClientRect();
      hoverRect = r ? { left: r.left, width: r.width, height: r.height } : null;
      // Position the strip before it paints, not at the first move.
      void tick().then(() => onMove(e));
    } else if (clip.readable && onrest) {
      clearRest();
      restTimer = setTimeout(() => {
        restTimer = null;
        onrest?.();
      }, tokenMs('--clips-filmstrip-delay'));
    }
  }

  function onLeave() {
    clearRest();
    scrubbing = false;
    hoverRect = null;
  }

  function onMove(e: PointerEvent) {
    if (!scrubbing || !strip || !thumbEl || !stripEl || !lineEl) return;
    const r = hoverRect ?? thumbEl.getBoundingClientRect();
    if (r.width <= 0) return;
    const f = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    const i = Math.min(strip.tiles - 1, Math.floor(f * strip.tiles));
    // Cover-fit one tile into the thumbnail box.
    const scale = Math.max(r.width / strip.tile_width, r.height / strip.tile_height);
    const tw = strip.tile_width * scale;
    const th = strip.tile_height * scale;
    stripEl.style.backgroundSize = `${tw * strip.tiles}px ${th}px`;
    stripEl.style.backgroundPosition = `${-i * tw + (r.width - tw) / 2}px ${(r.height - th) / 2}px`;
    lineEl.style.transform = `scaleX(${f})`;
  }

  onDestroy(clearRest);
</script>

<!-- svelte-ignore a11y_click_events_have_key_events (the listbox in Clips.svelte handles the keys) -->
<div
  bind:this={el}
  {id}
  class="cell"
  role="option"
  aria-selected={selected}
  aria-label={accessibleName}
  tabindex={tabStop ? 0 : -1}
  data-path={clip.path}
  data-state={demo}
  {onclick}
  {oncontextmenu}
  {onfocus}
>
  <!-- svelte-ignore a11y_no_static_element_interactions (hover scrub is a pointer-only preview) -->
  <div
    bind:this={thumbEl}
    class={['thumb', { selected, hover: demo?.includes('hover') }]}
    onpointerenter={onEnter}
    onpointerleave={onLeave}
    onpointermove={onMove}
  >
    {#if placeholder}
      <span class="placeholder"><Spark size="var(--clips-placeholder-mark)" color="var(--bg-3)" /></span>
    {:else if thumb}
      <img src={thumb} alt="" loading="lazy" decoding="async" draggable="false" />
    {/if}
    {#if scrubbing && stripUrl}
      <div bind:this={stripEl} class="strip" style:background-image={`url("${stripUrl}")`}></div>
      <div bind:this={lineEl} class="line"></div>
    {/if}
    {#if clip.readable}
      <span class="duration num-s" aria-hidden="true">{formatDuration(clip.duration_s)}</span>
    {/if}
    {#if oncheck}
      <span class={['check-slot', { shown: selected || selecting }]}><Check on={selected} onThumb onclick={() => oncheck?.()} /></span>
    {/if}
    {#if onshare && clip.readable}
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions (a pointer shortcut; the menu has it for the keyboard) -->
      <span
        class="share"
        aria-hidden="true"
        {@attach tooltip(() => SHARE_TIP)}
        onclick={(e) => {
          e.stopPropagation();
          onshare?.();
        }}><Icon name="share" /></span
      >
    {/if}
    {#if frozen}
      <span class="frozen micro" aria-hidden="true" {@attach tooltip(() => FROZEN_BADGE_TIP)}>{FROZEN_BADGE}</span>
    {/if}
  </div>

  {#if renaming}
    <div class="rename">
      <TextField
        label="Clip name"
        bind:value={renameValue}
        bind:el={renameInput}
        onkeydown={onRenameKey}
        onblur={() => onrenamecancel?.()}
        aria-invalid={renameError ? true : undefined}
      />
      {#if renameError}<p class="small error" role="alert">{renameError}</p>{/if}
    </div>
  {:else}
    <div class="name label">{clip.title}</div>
  {/if}
  {#if clip.readable}
    <div class="meta small" aria-hidden="true"><GameDot game={clip.game} /><span class="text">{meta}</span></div>
  {:else}
    <div class="meta small unreadable" aria-hidden="true"><span class="text">Unreadable</span></div>
  {/if}
</div>

<style>
  .cell {
    display: flex;
    flex-direction: column;
    min-width: 0;
    /* Scrolled into view by the keyboard: room for the focus outline around the thumbnail. */
    scroll-margin: calc(var(--clips-focus-offset) + var(--focus-width));
  }

  /* The focus outline goes around the thumbnail, outside the selection ring (5.2), not around
     the whole cell. */
  .cell:focus-visible,
  .cell[data-state~='focus'] {
    outline: none;
  }

  .cell:focus-visible .thumb,
  .cell[data-state~='focus'] .thumb {
    outline: var(--focus-width) solid var(--focus-color);
    outline-offset: var(--clips-focus-offset);
  }

  .thumb {
    position: relative;
    aspect-ratio: var(--clips-thumb-aspect);
    border-radius: var(--r-3);
    background: var(--bg-1);
    overflow: hidden;
    transition:
      transform var(--t-fast) var(--ease-spring),
      box-shadow var(--t-fast) var(--ease);
  }

  /* Hover: the thumbnail rises and floats. No scale, overlay, glyph or filter. */
  .cell:hover .thumb,
  .thumb.hover {
    transform: translateY(calc(var(--clips-lift) * -1));
    box-shadow: var(--shadow-lift);
  }

  /* Selected: a ring of --bg-0 and then --accent, following the radius. */
  .thumb.selected {
    box-shadow:
      0 0 0 var(--clips-ring) var(--bg-0),
      0 0 0 calc(var(--clips-ring) * 2) var(--accent);
  }

  .cell:hover .thumb.selected,
  .thumb.selected.hover {
    box-shadow:
      0 0 0 var(--clips-ring) var(--bg-0),
      0 0 0 calc(var(--clips-ring) * 2) var(--accent),
      var(--shadow-lift);
  }

  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .placeholder {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .strip {
    position: absolute;
    inset: 0;
    background-repeat: no-repeat;
  }

  /* The scrub position along the bottom edge, clipped by the thumbnail's rounded corners. */
  .line {
    position: absolute;
    left: 0;
    bottom: 0;
    width: 100%;
    height: var(--clips-scrub-line);
    background: var(--accent);
    transform-origin: left center;
    transform: scaleX(0);
    will-change: transform;
  }

  .duration {
    position: absolute;
    right: var(--clips-duration-inset);
    bottom: var(--clips-duration-inset);
    display: inline-flex;
    align-items: center;
    height: var(--clips-pill-h);
    padding: 0 var(--clips-duration-pad);
    border-radius: var(--r-pill);
    background: var(--dim);
    color: var(--fg-0);
  }

  /* The frozen-picture badge (ui-spec 5.2): the duration pill's shape at the top left, its words
     in the warning color. */
  .frozen {
    position: absolute;
    left: var(--clips-duration-inset);
    top: var(--clips-duration-inset);
    display: inline-flex;
    align-items: center;
    height: var(--clips-pill-h);
    padding: 0 var(--clips-duration-pad);
    border-radius: var(--r-pill);
    background: var(--dim);
    color: var(--warn);
    white-space: nowrap;
  }

  /* The check (5.5): 8 px from the top-right corner, shown on hover, on a selected clip and on
     every clip while several are selected. */
  .check-slot {
    position: absolute;
    top: var(--clips-duration-inset);
    right: var(--clips-duration-inset);
    display: flex;
    opacity: 0;
    transition: opacity var(--t-fast) var(--ease);
  }

  .cell:hover .check-slot,
  .thumb.hover .check-slot,
  .check-slot.shown {
    opacity: 1;
  }

  /* Share (5.6): a round button 8 px from the bottom-left corner, shown on hover. */
  .share {
    position: absolute;
    left: var(--clips-duration-inset);
    bottom: var(--clips-duration-inset);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: var(--clips-share);
    height: var(--clips-share);
    border-radius: var(--r-pill);
    background: var(--dim);
    color: var(--fg-0);
    cursor: pointer;
    opacity: 0;
    transition:
      opacity var(--t-fast) var(--ease),
      background-color var(--t-fast) var(--ease),
      color var(--t-fast) var(--ease);
  }

  .cell:hover .share,
  .thumb.hover .share {
    opacity: 1;
  }

  .share:hover {
    background: var(--accent);
    color: var(--accent-ink);
  }

  .name {
    margin-top: var(--clips-title-gap);
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .rename {
    margin-top: var(--clips-title-gap);
  }

  .error {
    color: var(--err);
  }

  .meta {
    display: flex;
    align-items: center;
    gap: var(--clips-dot-gap);
    min-width: 0;
    margin-top: var(--clips-meta-gap);
    color: var(--fg-2);
    font-variant-numeric: tabular-nums;
  }

  .text {
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .meta.unreadable {
    color: var(--warn);
  }
</style>
