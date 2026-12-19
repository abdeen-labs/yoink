<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- Trim (ui-spec 6.2), drawn like a strip of film held between two grips: in the video lane a
     grip at each end (the in grip wholly before the in point, the out grip wholly after the out
     point) and a 3 px line along the lane's top and bottom between them; a 2 px line at each time
     through the ruler and the audio lanes; the move bar along the top of the ruler; --scrim over
     every lane outside the selection. Lives in the well's clipped layer; x = 0 is the well's left
     edge and the time axis starts `inset` px in. -->
<script lang="ts" module>
  /** The time shown above a handle while it is dragged; `x` on the time axis. */
  export interface TrimTip {
    x: number;
    t: number;
  }
</script>

<script lang="ts">
  import { editor, MIN_SELECTION_S } from '../../lib/stores/editor.svelte';
  import { snap } from './timeline';

  interface Props {
    /** Height of the ruler (px). */
    rulerHeight: number;
    /** Height of the video lane's body (px), where the grips and the frame are. */
    videoHeight: number;
    /** Where the time axis starts in the well (px). */
    inset: number;
    /** Shows a frame in the preview. */
    seek: (t: number) => void;
    /** The playhead's time, a snap target. */
    playhead: () => number;
    /** Pauses playback (a drag starts). */
    pause: () => void;
    /** The drag tooltip, drawn by the timeline outside the clipped layer. */
    tip?: TrimTip | null;
  }

  let { rulerHeight, videoHeight, inset, seek, playhead, pause, tip = $bindable(null) }: Props = $props();

  const start = $derived(editor.viewStart);
  const pps = $derived(editor.scale);
  const range = $derived(editor.range);
  const xIn = $derived((range.in_s - start) * pps);
  const xOut = $derived((range.out_s - start) * pps);
  const trimmed = $derived(editor.model.trim !== null);

  const KINDS = ['in', 'out'] as const;

  // The playhead is a snap target where it was when the drag started (the drag moves it). A grip
  // lies beside its time, so where it was grabbed is kept: pressing it does not move the time.
  // Cache `originX` (host left + inset) at pointerdown so moves never force layout reads.
  type Drag =
    | { kind: 'in' | 'out'; snapT: number; grab: number; originX: number }
    | { kind: 'move'; grabT: number; startIn: number; originX: number };
  let drag = $state<Drag | null>(null);

  $effect(() => {
    tip = drag && drag.kind !== 'move' ? { x: drag.kind === 'in' ? xIn : xOut, t: drag.kind === 'in' ? range.in_s : range.out_s } : null;
  });

  function hostOriginX(el: HTMLElement): number {
    const host = el.closest('.trim') as HTMLElement | null;
    return (host?.getBoundingClientRect().left ?? 0) + inset;
  }

  function down(e: PointerEvent, kind: 'in' | 'out' | 'move') {
    if (e.button !== 0 || editor.exportLocked) return;
    e.preventDefault();
    e.stopPropagation();
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    pause();
    editor.begin();
    const originX = hostOriginX(el);
    const t0 = start + (e.clientX - originX) / pps;
    drag =
      kind === 'move'
        ? { kind, grabT: t0, startIn: range.in_s, originX }
        : { kind, snapT: playhead(), grab: t0 - (kind === 'in' ? range.in_s : range.out_s), originX };
  }

  function move(e: PointerEvent) {
    if (!drag) return;
    const raw = start + (e.clientX - drag.originX) / pps;
    const d = editor.duration;
    const fps = editor.fps;
    const frame = (t: number) => Math.round(t * fps) / fps;
    if (drag.kind === 'move') {
      editor.moveSelection(frame(drag.startIn + raw - drag.grabT));
      seek(editor.range.in_s);
      return;
    }
    const at = raw - drag.grab;
    const t = e.altKey ? at : snap(at, [drag.snapT, 0, d], pps);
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
</script>

<div
  class="trim"
  class:locked={editor.exportLocked}
  style:--ruler="{rulerHeight}px"
  style:--video="{videoHeight}px"
  style:--x-in="{inset + xIn}px"
  style:--x-out="{inset + xOut}px"
>
  <div class="scrim before"></div>
  <div class="scrim after"></div>
  <span class="line in-line"></span>
  <span class="line out-line"></span>
  <span class="frame top"></span>
  <span class="frame bottom"></span>
  {#if trimmed}
    <span class="move-bar"></span>
    <!-- svelte-ignore a11y_no_static_element_interactions: pointer only; I, O and X do the same -->
    <div
      class="move-hit"
      class:dragging={drag?.kind === 'move'}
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
      data-handle={kind}
      onpointerdown={(e) => down(e, kind)}
      onpointermove={move}
      onpointerup={up}
      onpointercancel={up}
      ondblclick={() => reset(kind)}
    >
      <span class="grip"><span class="pill"></span></span>
    </div>
  {/each}
</div>

<style>
  .trim {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }

  /* An export runs: the handles and the move bar do not react (clicks reach the timeline). */
  .locked .handle,
  .locked .move-hit {
    pointer-events: none;
  }

  /* Every lane outside the selection (the ruler is not a lane). */
  .scrim {
    position: absolute;
    top: var(--ruler);
    bottom: 0;
    background: var(--scrim);
  }

  .scrim.before {
    left: 0;
    width: max(0px, var(--x-in));
  }

  .scrim.after {
    left: var(--x-out);
    right: 0;
  }

  /* 2 px at each time through the ruler and the audio lanes, just outside the selection (the
     grips cover them in the video lane). */
  .line {
    position: absolute;
    top: 0;
    bottom: 0;
    width: var(--ed-trim-line);
    background: var(--accent);
  }

  .in-line {
    left: calc(var(--x-in) - var(--ed-trim-line));
  }

  .out-line {
    left: var(--x-out);
  }

  /* The frame: 3 px along the video lane's top and bottom edges between the grips. */
  .frame {
    position: absolute;
    left: var(--x-in);
    width: max(0px, calc(var(--x-out) - var(--x-in)));
    height: var(--ed-frame);
    background: var(--accent);
  }

  .frame.top {
    top: var(--ruler);
  }

  .frame.bottom {
    top: calc(var(--ruler) + var(--video) - var(--ed-frame));
  }

  /* The move bar: 3 px with round ends along the top of the ruler; grabbed in a taller band. */
  .move-bar {
    position: absolute;
    top: 0;
    left: var(--x-in);
    width: max(0px, calc(var(--x-out) - var(--x-in)));
    height: var(--ed-frame);
    border-radius: var(--r-pill);
    background: var(--accent);
  }

  .move-hit {
    position: absolute;
    top: 0;
    left: var(--x-in);
    width: max(0px, calc(var(--x-out) - var(--x-in)));
    height: var(--ed-move-hit);
    pointer-events: auto;
    cursor: grab;
    touch-action: none;
  }

  .move-hit.dragging {
    cursor: grabbing;
  }

  /* A handle: 20 px wide over the full timeline height, centered on its grip. */
  .handle {
    position: absolute;
    top: 0;
    bottom: 0;
    width: var(--ed-trim-hit);
    pointer-events: auto;
    cursor: ew-resize;
    touch-action: none;
  }

  .handle.in {
    left: calc(var(--x-in) - var(--ed-grip-w) / 2 - var(--ed-trim-hit) / 2);
  }

  .handle.out {
    left: calc(var(--x-out) + var(--ed-grip-w) / 2 - var(--ed-trim-hit) / 2);
  }

  /* A grip: 14 wide, the video lane's height, outer corners rounded, a 4 x 16 pill inside. */
  .grip {
    position: absolute;
    top: var(--ruler);
    left: calc((var(--ed-trim-hit) - var(--ed-grip-w)) / 2);
    display: flex;
    align-items: center;
    justify-content: center;
    width: var(--ed-grip-w);
    height: var(--video);
    background: var(--accent);
    transition: background-color var(--t-fast) var(--ease);
  }

  .in .grip {
    border-radius: var(--r-1) 0 0 var(--r-1);
  }

  .out .grip {
    border-radius: 0 var(--r-1) var(--r-1) 0;
  }

  .handle:hover .grip {
    background: var(--accent-hover);
  }

  .pill {
    width: var(--ed-grip-pill-w);
    height: var(--ed-grip-pill-h);
    border-radius: var(--r-pill);
    background: var(--accent-ink);
  }
</style>
