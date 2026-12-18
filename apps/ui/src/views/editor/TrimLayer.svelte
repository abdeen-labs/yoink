<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- Trim (ui-spec 6.2): the in and out handles with their tabs in the ruler, the scrim outside
     the selection and the accent line along the top of the ruler, which moves the selection. -->
<script lang="ts">
  import { formatTimecode } from '../../lib/format';
  import { editor, MIN_SELECTION_S } from '../../lib/stores/editor.svelte';
  import { snap } from './timeline';

  interface Props {
    /** Height of the ruler (px), where the tabs sit. */
    rulerHeight: number;
    /** Shows a frame in the preview. */
    seek: (t: number) => void;
    /** The playhead's time, a snap target. */
    playhead: () => number;
    /** Pauses playback (a drag starts). */
    pause: () => void;
  }

  let { rulerHeight, seek, playhead, pause }: Props = $props();

  const start = $derived(editor.viewStart);
  const pps = $derived(editor.scale);
  const range = $derived(editor.range);
  const xIn = $derived((range.in_s - start) * pps);
  const xOut = $derived((range.out_s - start) * pps);
  const trimmed = $derived(editor.model.trim !== null);

  const KINDS = ['in', 'out'] as const;

  // The playhead is a snap target where it was when the drag started (the drag moves it).
  type Drag = { kind: 'in' | 'out'; snapT: number } | { kind: 'move'; grabT: number; startIn: number };
  let drag = $state<Drag | null>(null);

  function timeAt(e: PointerEvent, el: HTMLElement): number {
    const host = el.closest('.bodies') as HTMLElement | null;
    const left = host?.getBoundingClientRect().left ?? 0;
    return start + (e.clientX - left) / pps;
  }

  function down(e: PointerEvent, kind: 'in' | 'out' | 'move') {
    if (e.button !== 0 || editor.exportLocked) return;
    e.preventDefault();
    e.stopPropagation();
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    pause();
    editor.begin();
    drag = kind === 'move' ? { kind, grabT: timeAt(e, el), startIn: range.in_s } : { kind, snapT: playhead() };
  }

  function move(e: PointerEvent) {
    if (!drag) return;
    const el = e.currentTarget as HTMLElement;
    const raw = timeAt(e, el);
    const d = editor.duration;
    const fps = editor.fps;
    const frame = (t: number) => Math.round(t * fps) / fps;
    if (drag.kind === 'move') {
      editor.moveSelection(frame(drag.startIn + raw - drag.grabT));
      seek(editor.range.in_s);
      return;
    }
    const t = e.altKey ? raw : snap(raw, [drag.snapT, 0, d], pps);
    if (drag.kind === 'in') {
      editor.setIn(frame(Math.max(0, Math.min(t, range.out_s - MIN_SELECTION_S))));
      seek(editor.range.in_s);
    } else {
      editor.setOut(frame(Math.min(d, Math.max(t, range.in_s + MIN_SELECTION_S))));
      seek(editor.range.out_s);
    }
  }

  function up(e: PointerEvent) {
    if (!drag) return;
    (e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId);
    drag = null;
    editor.end();
  }

  function reset(kind: 'in' | 'out') {
    if (editor.exportLocked) return;
    if (kind === 'in') editor.setIn(0);
    else editor.setOut(editor.duration);
  }

  const tipX = $derived(drag?.kind === 'out' ? xOut : xIn);
  const tipT = $derived(drag?.kind === 'out' ? range.out_s : range.in_s);
</script>

<div class="trim" class:locked={editor.exportLocked} style:--ruler="{rulerHeight}px">
  {#if trimmed}
    <div class="scrim" style:left="0" style:width="{Math.max(0, xIn)}px"></div>
    <div class="scrim" style:left="{Math.max(0, xOut)}px" style:right="0"></div>
    <!-- svelte-ignore a11y_no_static_element_interactions: pointer only; I, O and X do the same -->
    <div
      class="selection"
      class:dragging={drag?.kind === 'move'}
      style:left="{xIn}px"
      style:width="{Math.max(0, xOut - xIn)}px"
      onpointerdown={(e) => down(e, 'move')}
      onpointermove={move}
      onpointerup={up}
      onpointercancel={up}
    ></div>
  {/if}
  {#each KINDS as kind (kind)}
    <!-- svelte-ignore a11y_no_static_element_interactions: pointer only; I, O and X do the same -->
    <div
      class="handle {kind}"
      style:left="{kind === 'in' ? xIn : xOut}px"
      data-handle={kind}
      onpointerdown={(e) => down(e, kind)}
      onpointermove={move}
      onpointerup={up}
      onpointercancel={up}
      ondblclick={() => reset(kind)}
    >
      <span class="line"></span>
      <span class="tab"></span>
    </div>
  {/each}
  {#if drag && drag.kind !== 'move'}
    <span class="tip num-s" style:left="{tipX}px">{formatTimecode(tipT)}</span>
  {/if}
</div>

<style>
  /* An export runs: the handles and the selection do not react (clicks reach the timeline). */
  .locked .handle,
  .locked .selection {
    pointer-events: none;
  }

  .trim {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }

  .scrim {
    position: absolute;
    top: var(--ruler);
    bottom: 0;
    background: var(--scrim);
  }

  /* The accent line along the top of the ruler, grabbed in a 4 px band. */
  .selection {
    position: absolute;
    top: 0;
    height: var(--s-4);
    pointer-events: auto;
    cursor: grab;
    border-top: var(--hairline) solid var(--accent);
  }

  .selection.dragging {
    cursor: grabbing;
  }

  /* 16 px hit area over the full height, centred on the 1 px line. */
  .handle {
    position: absolute;
    top: 0;
    bottom: 0;
    width: var(--trim-hit);
    margin-left: calc(var(--trim-hit) / -2);
    pointer-events: auto;
    cursor: ew-resize;
    touch-action: none;
  }

  .line {
    position: absolute;
    top: 0;
    bottom: 0;
    left: calc(var(--trim-hit) / 2);
    width: var(--hairline);
    background: var(--accent);
  }

  .out .line {
    left: calc(var(--trim-hit) / 2 - var(--hairline));
  }

  .tab {
    position: absolute;
    top: calc((var(--ruler) - var(--trim-tab-h)) / 2);
    width: var(--trim-tab-w);
    height: var(--trim-tab-h);
    background: var(--accent);
  }

  /* The in tab's flat edge is on the left (on the line); the out tab is mirrored. */
  .in .tab {
    left: calc(var(--trim-hit) / 2);
    border-radius: 0 var(--r-1) var(--r-1) 0;
  }

  .out .tab {
    right: calc(var(--trim-hit) / 2);
    border-radius: var(--r-1) 0 0 var(--r-1);
  }

  .handle:hover .tab {
    background: var(--accent-hover);
  }

  .tip {
    position: absolute;
    bottom: calc(100% + var(--s-4));
    transform: translateX(-50%);
    padding: var(--s-4) var(--s-8);
    border-radius: var(--r-1);
    background: var(--bg-4);
    color: var(--fg-0);
    white-space: nowrap;
    pointer-events: none;
  }
</style>
