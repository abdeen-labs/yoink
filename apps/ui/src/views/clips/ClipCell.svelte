<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  One clip in the library grid (ui-spec 5.2): thumbnail with the duration badge, title, and the
  time and size line. Hovering a clip with a cached filmstrip scrubs through it. Selection,
  keyboard and menus belong to the grid (Clips.svelte); this cell only reports pointer events.
-->
<script lang="ts">
  import { onDestroy, tick } from 'svelte';
  import { backend, type ClipEntry, type FilmstripInfo } from '../../lib/api';
  import { bytesWords, durationWords, formatBytes, formatClock, formatDuration } from '../../lib/format';
  import TextField from '../../lib/ui/TextField.svelte';
  import { tokenMs } from '../../lib/ui/tokens';

  interface Props {
    clip: ClipEntry;
    /** URL of the thumbnail, once there is one. */
    thumb?: string | undefined;
    /** The cached filmstrip; hovering scrubs through it. */
    strip?: FilmstripInfo | undefined;
    selected?: boolean;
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
    onpointerdown?: ((e: PointerEvent) => void) | undefined;
    onclick?: ((e: MouseEvent) => void) | undefined;
    ondblclick?: ((e: MouseEvent) => void) | undefined;
    oncontextmenu?: ((e: MouseEvent) => void) | undefined;
    onfocus?: (() => void) | undefined;
    onrenamecommit?: ((name: string) => void) | undefined;
    onrenamecancel?: (() => void) | undefined;
    el?: HTMLElement | undefined;
  }

  let {
    clip,
    thumb,
    strip,
    selected = false,
    tabStop = false,
    renaming = false,
    renameError = null,
    id,
    demo,
    onnear,
    onrest,
    onpointerdown,
    onclick,
    ondblclick,
    oncontextmenu,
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
  const accessibleName = $derived(
    clip.readable
      ? [clip.title, clip.custom_name ? (clip.game ?? 'Desktop') : null, time, durationWords(clip.duration_s), bytesWords(clip.bytes)]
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

  function clearRest() {
    if (restTimer !== null) clearTimeout(restTimer);
    restTimer = null;
  }

  function onEnter(e: PointerEvent) {
    if (strip) {
      scrubbing = true;
      // Position the strip before it paints, not at the first move.
      void tick().then(() => onMove(e));
    } else if (clip.readable && onrest) {
      clearRest();
      restTimer = setTimeout(() => {
        restTimer = null;
        onrest?.();
      }, tokenMs('--t-filmstrip-delay'));
    }
  }

  function onLeave() {
    clearRest();
    scrubbing = false;
  }

  function onMove(e: PointerEvent) {
    if (!scrubbing || !strip || !thumbEl || !stripEl || !lineEl) return;
    const r = thumbEl.getBoundingClientRect();
    if (r.width <= 0) return;
    const f = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    const i = Math.min(strip.tiles - 1, Math.floor(f * strip.tiles));
    // Cover-fit one tile into the thumbnail box.
    const scale = Math.max(r.width / strip.tile_width, r.height / strip.tile_height);
    const tw = strip.tile_width * scale;
    const th = strip.tile_height * scale;
    stripEl.style.backgroundSize = `${tw * strip.tiles}px ${th}px`;
    stripEl.style.backgroundPosition = `${-i * tw + (r.width - tw) / 2}px ${(r.height - th) / 2}px`;
    lineEl.style.width = `${f * 100}%`;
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
  {onpointerdown}
  {onclick}
  {ondblclick}
  {oncontextmenu}
  {onfocus}
>
  <!-- svelte-ignore a11y_no_static_element_interactions (hover scrub is a pointer-only preview) -->
  <div
    bind:this={thumbEl}
    class="thumb"
    class:selected
    class:hover={demo?.includes('hover')}
    onpointerenter={onEnter}
    onpointerleave={onLeave}
    onpointermove={onMove}
  >
    {#if thumb}
      <img src={thumb} alt="" loading="lazy" decoding="async" draggable="false" />
    {/if}
    {#if scrubbing && stripUrl}
      <div bind:this={stripEl} class="strip" style:background-image={`url("${stripUrl}")`}></div>
      <div bind:this={lineEl} class="line"></div>
    {/if}
    {#if clip.readable}
      <span class="badge num-s" aria-hidden="true">{formatDuration(clip.duration_s)}</span>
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
    <div class="meta small" aria-hidden="true">{meta}</div>
  {:else}
    <div class="meta small unreadable" aria-hidden="true">Unreadable</div>
  {/if}
</div>

<style>
  .cell {
    display: flex;
    flex-direction: column;
    min-width: 0;
    border-radius: var(--r-2);
  }

  .thumb {
    position: relative;
    aspect-ratio: var(--thumb-aspect);
    border-radius: var(--r-2);
    background: var(--bg-1);
    overflow: hidden;
  }

  .thumb.selected {
    outline: var(--clip-selected-width) solid var(--fg-0);
    outline-offset: var(--clip-selected-offset);
  }

  .thumb:hover,
  .thumb.hover {
    filter: brightness(var(--thumb-hover-brightness));
  }

  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .strip {
    position: absolute;
    inset: 0;
    background-repeat: no-repeat;
  }

  .line {
    position: absolute;
    left: 0;
    bottom: 0;
    width: 0;
    height: var(--scrub-line);
    background: var(--fg-0);
  }

  .badge {
    position: absolute;
    right: var(--s-8);
    bottom: var(--s-8);
    padding: var(--badge-pad-y) var(--badge-pad-x);
    border-radius: var(--r-1);
    background: var(--badge-bg);
    color: var(--fg-0);
  }

  .name {
    margin-top: var(--s-8);
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .rename {
    margin-top: var(--s-8);
  }

  .error {
    color: var(--err);
  }

  .meta {
    color: var(--fg-1);
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .meta.unreadable {
    color: var(--warn);
  }
</style>
