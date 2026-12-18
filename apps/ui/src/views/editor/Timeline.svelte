<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The timeline (ui-spec 6.2): lane headers on the left; ruler, filmstrip and waveforms on the
     right with the trim layer and the playhead over them; a scroll bar when zoomed. -->
<script lang="ts">
  import { backend } from '../../lib/api';
  import { formatVideoMode } from '../../lib/format';
  import { audibleLanes, editor, GAIN_MIN_DB } from '../../lib/stores/editor.svelte';
  import { tokenPx } from '../../lib/ui/tokens';
  import AudioLaneHeader from './AudioLaneHeader.svelte';
  import Filmstrip from './Filmstrip.svelte';
  import { rulerTicks } from './timeline';
  import TrimLayer from './TrimLayer.svelte';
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

  const rulerH = tokenPx('--ruler-h');
  const videoH = tokenPx('--lane-video-h');
  const audioH = tokenPx('--lane-audio-h');
  const hairline = tokenPx('--hairline');
  const tabW = tokenPx('--trim-tab-w');
  const labelPad = tokenPx('--s-4');

  // Width of one digit of the ruler labels (num-s, monospaced), measured once.
  const digitW = (() => {
    const css = getComputedStyle(document.documentElement);
    const g = document.createElement('canvas').getContext('2d');
    if (!g) return tokenPx('--fs-num-s') * 0.6;
    g.font = `${css.getPropertyValue('--fs-num-s').trim()} ${css.getPropertyValue('--font-mono').trim()}`;
    return g.measureText('0').width;
  })();

  // A label whose box overlaps a trim tab is not drawn (its tick stays); decided with the tabs'
  // positions, so dragging a handle hides and shows labels in the same update.
  const tabs = $derived.by(() => {
    if (!open) return [];
    const r = editor.range;
    const xIn = (r.in_s - start) * pps;
    const xOut = (r.out_s - start) * pps;
    return [
      [xIn, xIn + tabW],
      [xOut - tabW, xOut],
    ] as const;
  });
  function labelShown(x: number, text: string): boolean {
    const right = x + labelPad + text.length * digitW;
    return !tabs.some(([a, b]) => x < b && right > a);
  }

  const strip = $derived(editor.strip.state === 'ready' ? editor.strip.value : null);
  const stripUrl = $derived(strip ? backend.fileUrl(strip.path) : null);
  const aspect = $derived(open && open.height > 0 ? open.width / open.height : 16 / 9);

  let headers: (AudioLaneHeader | undefined)[] = $state([]);
  let playheadEl: HTMLDivElement | undefined = $state();
  let bodies: HTMLDivElement | undefined = $state();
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

  $effect(() => {
    if (!bodies) return;
    const el = bodies;
    const ro = new ResizeObserver(() => {
      editor.bodyWidth = el.clientWidth;
      editor.clampView();
    });
    ro.observe(el);
    return () => ro.disconnect();
  });

  function timeAt(clientX: number): number {
    const left = bodies?.getBoundingClientRect().left ?? 0;
    return Math.max(0, Math.min(editor.duration, start + (clientX - left) / pps));
  }

  // Ruler: click or drag scrubs.
  let scrubbing = false;
  function rulerDown(e: PointerEvent) {
    if (e.button !== 0) return;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    scrubbing = true;
    seek(timeAt(e.clientX));
  }
  function rulerMove(e: PointerEvent) {
    if (scrubbing) seek(timeAt(e.clientX));
  }
  function rulerUp(e: PointerEvent) {
    if (!scrubbing) return;
    scrubbing = false;
    (e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId);
  }

  // Ctrl+wheel zooms about the pointer; Shift+wheel and horizontal wheels scroll.
  function onwheel(e: WheelEvent) {
    if (editor.duration <= 0) return;
    if (e.ctrlKey) {
      e.preventDefault();
      const left = bodies?.getBoundingClientRect().left ?? 0;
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
  const thumbWidth = $derived(editor.duration > 0 ? Math.max(tokenPx('--s-24'), (width / pps / editor.duration) * width) : width);
  let thumbGrab: { x: number; start: number } | null = null;
  function thumbDown(e: PointerEvent) {
    if (e.button !== 0) return;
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

<div class="timeline">
  <div class="headers">
    <div class="row ruler-row" aria-hidden="true"></div>
    <div class="row video-row">
      <div class="video-head">
        <span class="label">Video</span>
        <span class="small meta">
          {open ? `${formatVideoMode(open.height, open.fps)} · ${open.video_codec}` : ''}
        </span>
      </div>
    </div>
    {#each tracks as track, i (track.index)}
      <div class="row audio-row">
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

  <!-- The lane bodies: focusable, so the keyboard reaches the timeline (its keys are the
       editor's: arrows, Home, End, I, O). -->
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div
    class="bodies"
    bind:this={bodies}
    role="group"
    aria-label="Timeline"
    tabindex="0"
    {onwheel}
  >
    <div
      class="row ruler"
      role="presentation"
      onpointerdown={rulerDown}
      onpointermove={rulerMove}
      onpointerup={rulerUp}
      onpointercancel={rulerUp}
    >
      {#each ticks as tick (tick.t)}
        <span class="tick" class:major={tick.major} style:left="{tick.x}px"></span>
        {#if tick.label && labelShown(tick.x, tick.label)}<span class="tick-label num-s" style:left="{tick.x}px">{tick.label}</span>{/if}
      {/each}
    </div>
    <div class="row video-row">
      <Filmstrip {strip} url={stripUrl} {aspect} {start} {pps} {width} height={videoH - hairline} />
    </div>
    {#each tracks as track, i (track.index)}
      {@const p = editor.peaks[i]}
      <div class="row audio-row">
        <Waveform
          role={track.role}
          peaks={p?.state === 'ready' ? p.value : null}
          empty={track.empty}
          gain={linear(lanes[i]?.gain_db ?? 0)}
          audible={audible[i] ?? true}
          {start}
          {pps}
          {width}
          height={audioH - hairline}
        />
      </div>
    {/each}
    {#if open}<TrimLayer rulerHeight={rulerH} {seek} {playhead} {pause} />{/if}
    <div class="playhead" bind:this={playheadEl} aria-hidden="true"></div>
  </div>
</div>
{#if zoomed}
  <div class="scrollbar" aria-hidden="true">
    <div class="track">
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
  </div>
{/if}

<style>
  .timeline {
    display: flex;
    flex: none;
  }

  .headers {
    width: var(--lane-header-w);
    flex: none;
    border-right: var(--hairline) solid var(--line-1);
  }

  .bodies {
    position: relative;
    flex: 1;
    min-width: 0;
  }

  .row {
    box-sizing: border-box;
    border-bottom: var(--hairline) solid var(--line-1);
  }

  .ruler-row,
  .ruler {
    height: var(--ruler-h);
  }

  .video-row {
    height: var(--lane-video-h);
  }

  .audio-row {
    height: var(--lane-audio-h);
  }

  .video-head {
    display: flex;
    flex-direction: column;
    justify-content: center;
    height: 100%;
    padding: 0 var(--s-12);
  }

  .meta {
    color: var(--fg-1);
  }

  .ruler {
    position: relative;
    overflow: hidden;
    cursor: col-resize;
    touch-action: none;
  }

  .tick {
    position: absolute;
    bottom: 0;
    width: var(--tick-w);
    height: var(--tick-h);
    background: var(--line-2);
  }

  .tick.major {
    height: calc(var(--tick-h) * 2);
    background: var(--fg-2);
  }

  .tick-label {
    position: absolute;
    top: var(--s-4);
    padding-left: var(--s-4);
    /* 2.1: --fg-2 is the colour of ruler labels. */
    color: var(--fg-2);
    white-space: nowrap;
    pointer-events: none;
  }

  /* A 1 px line through the ruler and all lanes, with a 9 x 6 downward cap at the top. */
  .playhead {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    width: var(--hairline);
    background: var(--fg-0);
    pointer-events: none;
    will-change: transform;
  }

  .playhead::before {
    content: '';
    position: absolute;
    top: 0;
    left: calc((var(--playhead-cap-w) - var(--hairline)) / -2);
    width: var(--playhead-cap-w);
    height: var(--playhead-cap-h);
    background: var(--fg-0);
    clip-path: polygon(0 0, 100% 0, 50% 100%);
  }

  .scrollbar {
    display: flex;
    height: var(--timeline-scrollbar-h);
    flex: none;
    padding-left: calc(var(--lane-header-w) + var(--hairline));
    border-bottom: var(--hairline) solid var(--line-1);
  }

  .track {
    position: relative;
    flex: 1;
    background: var(--bg-1);
  }

  .thumb {
    position: absolute;
    top: 0;
    bottom: 0;
    border-radius: var(--r-1);
    background: var(--bg-4);
    touch-action: none;
  }

  .thumb:hover {
    background: var(--fg-3);
  }
</style>
