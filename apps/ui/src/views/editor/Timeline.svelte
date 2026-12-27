<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The lanes block of the timeline card (ui-spec 6.1, 6.2): the lane header column (216 px, on
     the card's color) and, to its right, the well: one rounded --bg-0 rectangle holding the
     ruler, the filmstrip and the waveforms with hairlines between them, the trim and the
     playhead over them, and the zoom scroll bar at its bottom. The time axis is inset by a grip's
     width at both ends, so the trim grips of the clip's ends are inside the well. -->
<script lang="ts">
  import { backend } from '../../lib/api';
  import { formatTimecode, formatVideoMode } from '../../lib/format';
  import { audibleLanes, editor, GAIN_MIN_DB } from '../../lib/stores/editor.svelte';
  import { tokenPx } from '../../lib/ui/tokens';
  import AudioLaneHeader from './AudioLaneHeader.svelte';
  import Filmstrip from './Filmstrip.svelte';
  import { rulerTicks, timeAtX } from './timeline';
  import TrimLayer, { type TrimTip } from './TrimLayer.svelte';
  import Waveform from './Waveform.svelte';

  interface Props {
    seek: (t: number) => void;
    playhead: () => number;
    pause: () => void;
  }

  let { seek, playhead, pause }: Props = $props();

  const open = $derived(editor.open);
  const tracks = $derived(open?.tracks ?? []);
  const lanes = $derived(editor.model.lanes);
  const audible = $derived(audibleLanes(lanes));
  const start = $derived(editor.viewStart);
  const pps = $derived(editor.scale);
  const width = $derived(editor.bodyWidth);
  const zoomed = $derived(editor.pps !== null);
  const ticks = $derived(rulerTicks(start, pps, width, editor.duration));

  const rulerH = tokenPx('--ed-ruler-h');
  const videoH = tokenPx('--ed-lane-video-h');
  const audioH = tokenPx('--ed-lane-audio-h');
  const hairline = tokenPx('--hairline');
  const inset = tokenPx('--ed-well-inset');
  const lineW = tokenPx('--ed-trim-line');
  const labelPad = tokenPx('--ed-tick-label-pad');

  let rulerEl: HTMLDivElement | undefined = $state();
  /** Width of one tabular digit of the ruler labels (num-s, Allo), measured once. */
  let digitW = $state(0);
  $effect(() => {
    if (!rulerEl || digitW > 0) return;
    const probe = document.createElement('span');
    probe.className = 'num-s';
    probe.style.position = 'absolute';
    probe.style.visibility = 'hidden';
    probe.textContent = '0000000000';
    rulerEl.append(probe);
    digitW = probe.getBoundingClientRect().width / 10;
    probe.remove();
  });

  // A label that a trim line would cross is not drawn (its tick stays). The lines lie just
  // outside the selection: [in - 2, in] and [out, out + 2].
  const lines = $derived.by(() => {
    if (!open) return [];
    const r = editor.range;
    const xIn = (r.in_s - start) * pps;
    const xOut = (r.out_s - start) * pps;
    return [
      [xIn - lineW, xIn],
      [xOut, xOut + lineW],
    ] as const;
  });
  function labelShown(x: number, text: string): boolean {
    const left = x + labelPad;
    const right = left + text.length * digitW;
    return !lines.some(([a, b]) => left < b && right > a);
  }

  const strip = $derived(editor.strip.state === 'ready' ? editor.strip.value : null);
  const stripUrl = $derived(strip ? backend.fileUrl(strip.path) : null);
  const aspect = $derived(open && open.height > 0 ? open.width / open.height : 16 / 9);

  let headers: (AudioLaneHeader | undefined)[] = $state([]);
  let playheadEl: HTMLDivElement | undefined = $state();
  let axisEl: HTMLDivElement | undefined = $state();
  let tip: TrimTip | null = $state(null);
  let lastT = 0;

  /** Moves the playhead (a CSS transform; called from the frame callback). */
  export function setPlayhead(t: number): void {
    lastT = t;
    if (!playheadEl) return;
    const x = (t - editor.viewStart) * editor.scale;
    const visible = x >= -1 && x <= editor.bodyWidth + 1;
    playheadEl.style.transform = `translateX(${Math.round(x)}px)`;
    playheadEl.style.visibility = visible ? 'visible' : 'hidden';
  }

  /** Lane levels (dBFS by lane), or null to empty the meters. */
  export function setLevels(levels: number[] | null): void {
    headers.forEach((h, i) => {
      if (!h) return;
      if (levels) h.setLevel(levels[i] ?? -Infinity);
      else h.resetLevel();
    });
  }

  // The view changed (zoom, scroll, resize): the playhead follows.
  $effect(() => {
    void start;
    void pps;
    setPlayhead(lastT);
  });

  // The time axis' width (the well less the inset at both ends).
  $effect(() => {
    if (!axisEl) return;
    const el = axisEl;
    const ro = new ResizeObserver(() => {
      editor.bodyWidth = el.clientWidth;
      editor.clampView();
    });
    ro.observe(el);
    return () => ro.disconnect();
  });

  // Scrubbing (6.2): a main-button press anywhere in the well (ruler, every lane's body, the
  // inset strips, the scroll bar's track) seeks, and the playhead follows the pointer until the
  // button is let go, also outside the well (the well captures the pointer). The trim handles,
  // the move bar and the scroll bar's thumb stop their presses from reaching the well. The move
  // listener exists only while the button is held. A press from another pointer during a scrub
  // (a second finger) is ignored; a press from the same pointer means its release was missed, so
  // the old scrub ends and a new one starts.
  let scrubId: number | null = null;
  let scrubLeft = 0;
  function scrubDown(e: PointerEvent) {
    if (e.button !== 0) return;
    if (scrubId !== null && e.pointerId !== scrubId) return;
    const el = e.currentTarget as HTMLElement;
    scrubId = e.pointerId;
    scrubLeft = axisEl?.getBoundingClientRect().left ?? 0;
    try {
      // Taking the capture again is harmless when the old scrub still holds it.
      el.setPointerCapture(e.pointerId);
    } catch {
      // Not an active pointer (a synthetic event): the press still scrubs within the well.
    }
    listen(el, true); // adding a listener that is already there does nothing
    seek(timeAtX(e.clientX - scrubLeft, start, pps, editor.duration));
  }
  function listen(el: HTMLElement, on: boolean) {
    const f = on ? el.addEventListener.bind(el) : el.removeEventListener.bind(el);
    f('pointermove', scrubMove as EventListener);
    f('pointerup', scrubEnd as EventListener);
    f('pointercancel', scrubEnd as EventListener);
    f('lostpointercapture', scrubEnd as EventListener);
  }
  function scrubMove(e: PointerEvent) {
    if (e.pointerId === scrubId) seek(timeAtX(e.clientX - scrubLeft, start, pps, editor.duration));
  }
  function scrubEnd(e: PointerEvent) {
    if (e.pointerId !== scrubId) return;
    scrubId = null;
    const el = e.currentTarget as HTMLElement;
    listen(el, false);
    if (el.hasPointerCapture(e.pointerId)) el.releasePointerCapture(e.pointerId);
  }

  // Ctrl+wheel zooms about the pointer; Shift+wheel and horizontal wheels scroll.
  function onwheel(e: WheelEvent) {
    if (editor.duration <= 0) return;
    if (e.ctrlKey) {
      e.preventDefault();
      const left = axisEl?.getBoundingClientRect().left ?? 0;
      const x = e.clientX - left;
      const t = start + x / pps;
      editor.zoomTo(pps * Math.exp(-e.deltaY * 0.002), t, x);
      return;
    }
    const dx = e.deltaX !== 0 ? e.deltaX : e.shiftKey ? e.deltaY : 0;
    if (dx === 0 || !zoomed) return;
    e.preventDefault();
    editor.scrollTo(start + dx / pps);
  }

  // Scroll bar thumb.
  const thumbLeft = $derived(editor.duration > 0 ? (start / editor.duration) * width : 0);
  const thumbWidth = $derived(
    editor.duration > 0 ? Math.max(tokenPx('--ed-scroll-thumb-min'), (width / pps / editor.duration) * width) : width,
  );
  let thumbGrab: { x: number; start: number } | null = null;
  function thumbDown(e: PointerEvent) {
    if (e.button !== 0) return;
    e.stopPropagation(); // the thumb's press scrolls, it does not scrub
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    thumbGrab = { x: e.clientX, start };
  }
  function thumbMove(e: PointerEvent) {
    if (!thumbGrab || width <= 0) return;
    editor.scrollTo(thumbGrab.start + ((e.clientX - thumbGrab.x) / width) * editor.duration);
  }
  function thumbUp(e: PointerEvent) {
    thumbGrab = null;
    (e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId);
  }

  const linear = (db: number) => (db <= GAIN_MIN_DB ? 0 : 10 ** (db / 20));
</script>

<div class="lanes">
  <div class="heads">
    <div class="head-ruler" aria-hidden="true"></div>
    <div class="video-head">
      <span class="label">Video</span>
      <span class="small meta">
        {open ? `${formatVideoMode(open.height, open.fps)} · ${open.video_codec}` : ''}
      </span>
    </div>
    {#each tracks as track, i (track.index)}
      <div class="audio-head">
        <AudioLaneHeader
          bind:this={headers[i]}
          lane={i}
          {track}
          edit={lanes[i] ?? { gain_db: 0, muted: false, solo: false }}
          focused={editor.focusLane === i}
        />
      </div>
    {/each}
  </div>

  <!-- The well: its pointer press scrubs (6.2) and takes the focus from the control that had it,
       so Space plays. It is no Tab stop: the timeline's keys (arrows, Home, End, I, O) are the
       editor's and work wherever the focus is. -->
  <div class="well" role="group" aria-label="Timeline" tabindex="-1" {onwheel} onpointerdown={scrubDown}>
    <div class="row ruler" role="presentation" bind:this={rulerEl}>
      <div class="axis" bind:this={axisEl}>
        {#each ticks as tick (tick.t)}
          <span class={['tick', { major: tick.major }]} style:left="{tick.x}px"></span>
          {#if tick.label && labelShown(tick.x, tick.label)}<span class="tick-label num-s" style:left="{tick.x}px"
              >{tick.label}</span
            >{/if}
        {/each}
      </div>
    </div>
    <div class="row video">
      <div class="axis">
        <Filmstrip {strip} url={stripUrl} {aspect} {start} {pps} {width} height={videoH - hairline} />
      </div>
    </div>
    {#each tracks as track, i (track.index)}
      {const p = $derived(editor.peaks[i])}
      {const last = $derived(i === tracks.length - 1)}
      <div class={['row audio', { last }]}>
        <div class="axis">
          <Waveform
            role={track.role}
            peaks={p?.state === 'ready' ? p.value : null}
            empty={track.empty}
            gain={linear(lanes[i]?.gain_db ?? 0)}
            audible={audible[i] ?? true}
            {start}
            {pps}
            {width}
            height={last ? audioH : audioH - hairline}
          />
        </div>
      </div>
    {/each}

    <!-- Over the lanes, clipped to the well's rounded shape: trim and playhead. -->
    <div class="layer">
      {#if open}<TrimLayer rulerHeight={rulerH} videoHeight={videoH - hairline} {inset} {seek} {playhead} {pause} bind:tip />{/if}
      <div class="playhead" bind:this={playheadEl} aria-hidden="true"></div>
    </div>
    {#if tip}
      <span class="tip num-s" style:left="{inset + tip.x}px">{formatTimecode(tip.t)}</span>
    {/if}

    {#if zoomed}
      <div class="scrollbar" aria-hidden="true">
        <!-- svelte-ignore a11y_no_static_element_interactions: pointer only; the wheel and keys scroll too -->
        <div
          class="thumb"
          style:left="{thumbLeft}px"
          style:width="{thumbWidth}px"
          onpointerdown={thumbDown}
          onpointermove={thumbMove}
          onpointerup={thumbUp}
          onpointercancel={thumbUp}
        ></div>
      </div>
    {/if}
  </div>
</div>

<style>
  /* 24 + 48 + 3 x 56 = 240. */
  .lanes {
    display: flex;
    height: var(--ed-lanes-h);
    flex: none;
  }

  /* The lane header column, on the card's color, no lines between headers. */
  .heads {
    width: var(--ed-head-w);
    flex: none;
  }

  .head-ruler {
    height: var(--ed-ruler-h);
  }

  .video-head {
    display: flex;
    flex-direction: column;
    justify-content: center;
    height: var(--ed-lane-video-h);
    padding: 0 var(--ed-head-pad-x);
  }

  .meta {
    color: var(--fg-2);
  }

  .audio-head {
    height: var(--ed-lane-audio-h);
  }

  /* The well: --bg-0, radius --r-2, 12 px from the card's right edge. */
  .well {
    position: relative;
    flex: 1;
    min-width: 0;
    margin-right: var(--ed-well-right);
    border-radius: var(--r-2);
    background: var(--bg-0);
    /* A touch or pen press scrubs like the mouse, it does not pan. */
    touch-action: none;
  }

  /* A key pressed after a click in the well would otherwise draw the focus ring around it. */
  .well:focus-visible {
    outline: none;
  }

  /* Rows span the well; a hairline under each but the last. */
  .row {
    display: flex;
    border-bottom: var(--hairline) solid var(--line-1);
  }

  .row.last {
    border-bottom: 0;
  }

  .ruler {
    height: var(--ed-ruler-h);
  }

  .video {
    height: var(--ed-lane-video-h);
  }

  .audio {
    height: var(--ed-lane-audio-h);
  }

  /* The time axis: the row less a grip's width at both ends. */
  .axis {
    position: relative;
    flex: 1;
    min-width: 0;
    margin: 0 var(--ed-well-inset);
  }

  .ruler .axis {
    overflow: hidden;
  }

  .tick {
    position: absolute;
    bottom: 0;
    width: var(--ed-tick-w);
    height: var(--ed-tick-minor);
    margin-left: calc(var(--ed-tick-w) / -2);
    border-radius: var(--r-pill) var(--r-pill) 0 0;
    background: var(--line-2);
  }

  .tick.major {
    height: var(--ed-tick-major);
    background: var(--fg-2);
  }

  .tick-label {
    position: absolute;
    top: var(--ed-tick-label-pad);
    padding-left: var(--ed-tick-label-pad);
    /* 2.1: --fg-2 is the color of ruler labels. */
    color: var(--fg-2);
    white-space: nowrap;
    pointer-events: none;
  }

  .layer {
    position: absolute;
    inset: 0;
    overflow: hidden;
    border-radius: var(--r-2);
    pointer-events: none;
  }

  /* A 2 px line through the ruler and every lane, with a 10 px round head at the top of the
     ruler, centered on it. Moved by a transform from the frame callback. */
  .playhead {
    position: absolute;
    top: 0;
    bottom: 0;
    left: calc(var(--ed-well-inset) - var(--ed-playhead-w) / 2);
    width: var(--ed-playhead-w);
    background: var(--fg-0);
    will-change: transform;
  }

  .playhead::before {
    content: '';
    position: absolute;
    top: 0;
    left: calc((var(--ed-playhead-head) - var(--ed-playhead-w)) / -2);
    width: var(--ed-playhead-head);
    height: var(--ed-playhead-head);
    border-radius: var(--r-pill);
    background: var(--fg-0);
  }

  /* The time while a handle is dragged, above the timeline. */
  .tip {
    position: absolute;
    bottom: calc(100% + var(--s-4));
    transform: translateX(-50%);
    padding: var(--tooltip-pad-y) var(--tooltip-pad-x);
    border-radius: var(--r-1);
    background: var(--bg-4);
    box-shadow: var(--shadow-float);
    color: var(--fg-0);
    white-space: nowrap;
    pointer-events: none;
  }

  /* Zoomed: a 6 px pill scroll bar along the bottom of the well, under the time axis. */
  .scrollbar {
    position: absolute;
    left: var(--ed-well-inset);
    right: var(--ed-well-inset);
    bottom: var(--ed-scroll-inset);
    height: var(--ed-scroll-h);
    border-radius: var(--r-pill);
    background: var(--bg-2);
  }

  .thumb {
    position: absolute;
    top: 0;
    bottom: 0;
    border-radius: var(--r-pill);
    background: var(--bg-4);
    touch-action: none;
  }

  .thumb:hover {
    background: var(--fg-3);
  }
</style>
