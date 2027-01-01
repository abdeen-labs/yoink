<!-- SPDX-License-Identifier: MPL-2.0
     Copyright Abdeen Industries -->
<!-- The crop's frame over the whole picture (ui-spec 6.1): --scrim outside it, a line in --accent
     around it, lines at the thirds, a dot at each corner and a pill on each edge. Dragging inside
     moves it; a dot or a pill resizes it, held to the shape chosen in the bar. -->
<script lang="ts">
  import { HANDLES, moveCrop, ratioOf, resizeCrop, type Handle, type Rect } from '../../lib/crop';
  import type { Crop } from '../../lib/api';
  import { editor } from '../../lib/stores/editor.svelte';

  interface Props {
    /** Where the whole picture is drawn in the preview. */
    rect: Rect;
  }

  let { rect }: Props = $props();

  const frame = $derived(editor.frame);
  /** Preview pixels per pixel of the video. */
  const scale = $derived(editor.size.width > 0 ? rect.width / editor.size.width : 1);

  /** The frame and the pointer as the drag started, so a drag past an edge comes back exactly. */
  let drag: { handle: Handle | null; x: number; y: number; from: Crop } | null = null;

  function down(e: PointerEvent, handle: Handle | null) {
    if (e.button !== 0 || editor.exportLocked || drag) return;
    e.preventDefault();
    e.stopPropagation();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    editor.begin();
    drag = { handle, x: e.clientX, y: e.clientY, from: { ...frame } };
  }

  function move(e: PointerEvent) {
    if (!drag) return;
    const dx = (e.clientX - drag.x) / scale;
    const dy = (e.clientY - drag.y) / scale;
    editor.setCrop(
      drag.handle === null
        ? moveCrop(drag.from, dx, dy, editor.size)
        : resizeCrop(drag.from, drag.handle, dx, dy, editor.size, ratioOf(editor.aspect)),
    );
  }

  function up() {
    if (!drag) return;
    drag = null;
    editor.end();
  }
</script>

<div class="layer" style={`left:${rect.left}px;top:${rect.top}px;width:${rect.width}px;height:${rect.height}px`}>
  <div class="shade">
    <div
      class="hole"
      style={`left:${frame.x * scale}px;top:${frame.y * scale}px;width:${frame.width * scale}px;height:${frame.height * scale}px`}
    ></div>
  </div>
  <!-- svelte-ignore a11y_no_static_element_interactions (the arrow keys do the same, Editor.svelte) -->
  <div
    class="frame"
    style={`left:${frame.x * scale}px;top:${frame.y * scale}px;width:${frame.width * scale}px;height:${frame.height * scale}px`}
    onpointerdown={(e) => down(e, null)}
    onpointermove={move}
    onpointerup={up}
    onpointercancel={up}
    onlostpointercapture={up}
  >
    <div class="thirds across"></div>
    <div class="thirds down"></div>
    {#each HANDLES as h (h)}
      <div class={['handle', h, h.length === 2 ? 'corner' : 'edge']} data-handle={h} onpointerdown={(e) => down(e, h)}>
        <span class="mark"></span>
      </div>
    {/each}
  </div>
</div>

<style>
  .layer {
    position: absolute;
  }

  .shade {
    position: absolute;
    inset: 0;
    overflow: hidden;
  }

  /* Everything in the picture but the crop is dimmed. */
  .hole {
    position: absolute;
    box-shadow: 0 0 0 100vmax var(--scrim);
  }

  .frame {
    position: absolute;
    outline: var(--ed-crop-line) solid var(--accent);
    cursor: move;
    touch-action: none;
  }

  .thirds {
    position: absolute;
    pointer-events: none;
  }

  .across {
    inset: 33.333% 0;
    border-block: var(--hairline) solid var(--ed-crop-third);
  }

  .down {
    inset: 0 33.333%;
    border-inline: var(--hairline) solid var(--ed-crop-third);
  }

  /* The hit area, centered on its corner or edge. */
  .handle {
    --half: calc(var(--ed-crop-hit) / -2);
    position: absolute;
    display: grid;
    place-items: center;
    touch-action: none;
  }

  .corner {
    width: var(--ed-crop-hit);
    height: var(--ed-crop-hit);
  }

  .mark {
    border-radius: var(--r-pill);
    background: var(--accent);
    box-shadow: var(--shadow-knob);
  }

  .corner .mark {
    width: var(--ed-crop-dot);
    height: var(--ed-crop-dot);
  }

  .n,
  .s {
    left: 0;
    right: 0;
    height: var(--ed-crop-hit);
    cursor: ns-resize;
  }

  .e,
  .w {
    top: 0;
    bottom: 0;
    width: var(--ed-crop-hit);
    cursor: ew-resize;
  }

  .n .mark,
  .s .mark {
    width: var(--ed-crop-pill);
    height: var(--ed-crop-pill-w);
  }

  .e .mark,
  .w .mark {
    width: var(--ed-crop-pill-w);
    height: var(--ed-crop-pill);
  }

  .n,
  .nw,
  .ne {
    top: var(--half);
  }

  .s,
  .sw,
  .se {
    bottom: var(--half);
  }

  .w,
  .nw,
  .sw {
    left: var(--half);
  }

  .e,
  .ne,
  .se {
    right: var(--half);
  }

  .nw,
  .se {
    cursor: nwse-resize;
  }

  .ne,
  .sw {
    cursor: nesw-resize;
  }
</style>
