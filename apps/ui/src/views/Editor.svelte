<!-- SPDX-License-Identifier: MPL-2.0
     Copyright Abdeen Industries -->
<!-- The clip editor (ui-spec 6): notices, the preview card (the crop, or in crop mode the whole
     picture with the crop's frame and bar) and the timeline card (transport,
     lanes, footer), the export panel's card at the right when it is open, and the bar of a share
     over the preview (5.6); its header lives in the top bar (EditorHeader). Owns the preview engine, whose frame callback writes the
     playhead, time and meters straight to the DOM. -->
<script lang="ts">
  import '../styles/tokens-editor.css';
  import { onDestroy, untrack } from 'svelte';
  import { backend } from '../lib/api';
  import { isNumberField, isTextField } from '../lib/desktop-input';
  import { editor } from '../lib/stores/editor.svelte';
  import { batchExport } from '../lib/stores/batch-export.svelte';
  import { exportPanel } from '../lib/stores/export.svelte';
  import { nav } from '../lib/stores/nav.svelte';
  import { clipSave } from '../lib/stores/clip-save.svelte';
  import { FIX_ACTION, FROZEN_NOTICE } from '../lib/fullscreen';
  import { cards } from '../lib/stores/cards.svelte';
  import { previewLayout, wholePicture, type Rect } from '../lib/crop';
  import { tokenPx } from '../lib/ui/tokens';
  import { barOut } from './clips/bar-out';
  import FloatingBar from './clips/FloatingBar.svelte';
  import JobStatus from './clips/JobStatus.svelte';
  import NoticeBar from '../lib/ui/NoticeBar.svelte';
  import CropBar from './editor/CropBar.svelte';
  import CropLayer from './editor/CropLayer.svelte';
  import EditorFooter from './editor/EditorFooter.svelte';
  import ExportPanel from './editor/ExportPanel.svelte';
  import { PreviewEngine, type EngineLevels } from './editor/preview-engine';
  import Timeline from './editor/Timeline.svelte';
  import Transport from './editor/Transport.svelte';

  let video: HTMLVideoElement | undefined = $state();
  let previewEl: HTMLDivElement | undefined = $state();
  let transport: Transport | undefined = $state();
  let timeline: Timeline | undefined = $state();
  let engine: PreviewEngine | null = $state.raw(null);
  /** Last time shown, kept across an engine rebuild (rename). */
  let lastT = 0;
  /** Size of the preview card, and of the crop bar in it. */
  let boxW = $state(0);
  let boxH = $state(0);
  let barH = $state(0);

  // Open the clip the navigation asks for.
  $effect(() => {
    const path = nav.clip;
    if (path) untrack(() => void editor.load(path));
  });

  onDestroy(() => {
    void editor.close();
    batchExport.seen();
  });

  const open = $derived(editor.open);
  /** The picture stands still in part of the clip (D-59): a notice that opens the fix steps. */
  const frozen = $derived(open?.clip.picture_frozen === true);
  const videoUrl = $derived(open ? `${backend.fileUrl(open.clip.path)}?v=${open.clip.bytes}` : null);
  const audioUrls = $derived.by(() => {
    if (!open) return null;
    const urls: (string | null)[] = [];
    for (const a of editor.audio) {
      if (a.state === 'loading') return null;
      urls.push(a.state === 'ready' && a.value ? `${backend.fileUrl(a.value)}?v=${open.clip.bytes}` : null);
    }
    return urls;
  });
  const cropping = $derived(editor.cropping && open !== null);
  /** Where the picture is drawn; null fills the card with the whole picture. */
  const layout = $derived.by(() => {
    const crop = editor.model.crop;
    if (!open || boxW === 0 || !(cropping || crop)) return null;
    const box = { width: boxW, height: boxH };
    if (!cropping) return previewLayout(box, editor.size, crop ?? wholePicture(editor.size));
    const pad = tokenPx('--ed-crop-pad');
    return previewLayout(box, editor.size, wholePicture(editor.size), {
      x: pad,
      top: pad,
      bottom: barH + 2 * tokenPx('--ed-crop-bar-gap'),
    });
  });
  const rectStyle = (r: Rect) => `left:${r.left}px;top:${r.top}px;width:${r.width}px;height:${r.height}px`;
  const engineKey = $derived(videoUrl && audioUrls ? `${videoUrl}\n${audioUrls.join('\n')}` : null);

  function log(event: string, which: 'video' | number, detail: string) {
    const name = which === 'video' ? 'video' : `audio ${which}`;
    backend.uiLog(event === 'error' ? 'error' : 'info', `editor media ${name}: ${event} (${detail})`);
  }

  function onFrame(t: number, levels: EngineLevels | null) {
    lastT = t;
    transport?.setTime(t);
    timeline?.setPlayhead(t);
    if (levels) {
      timeline?.setLevels(levels.tracks);
      transport?.setLevels(levels.left, levels.right);
    }
    // Follow the playhead when it leaves the view (zoomed in, playing).
    if (editor.pps !== null && engine && !engine.paused) {
      const start = editor.viewStart;
      if (t < start || t > start + editor.visibleSeconds) editor.scrollTo(t);
    }
  }

  // The engine: built when the video and every track's audio file are known.
  $effect(() => {
    const key = engineKey;
    const v = video;
    if (!key || !v) return;
    const e = untrack(() => {
      const o = editor.open;
      if (!o || !audioUrls) return null;
      const made = new PreviewEngine(
        v,
        { fps: o.fps, duration: o.duration_s, tracks: o.tracks.map((t, i) => ({ index: t.index, url: audioUrls[i] ?? null })) },
        {
          frame: onFrame,
          playing: (p) => (editor.playing = p),
          fallback: () => {
            editor.fallback = true;
            backend.uiLog('warn', 'editor: Web Audio produced silence; using the volume fallback');
          },
          limiter: (active) => transport?.setLimiter(active),
          mediaError: (which, message) => {
            editor.mediaError = which === 'video' ? message : `${o.tracks[which]?.name ?? `Track ${which + 1}`}: ${message}`;
          },
          media: log,
        },
      );
      if (editor.fromStart) {
        editor.fromStart = false;
        lastT = 0;
      }
      if (lastT > 0) made.seek(lastT);
      return made;
    });
    if (!e) return;
    engine = e;
    if (import.meta.env.DEV) (window as unknown as { __yoinkEditor?: unknown }).__yoinkEditor = { engine: e, editor };
    return () => {
      e.destroy();
      if (engine === e) engine = null;
      transport?.setLimiter(false);
      transport?.resetLevels();
      timeline?.setLevels(null);
    };
  });

  // Edits reach the engine: gains and audibility, the range and loop, peaks for the watchdog.
  // Cache last applied values per lane so trim-only drags do not churn Web Audio gain ramps.
  let appliedLanes: { gainDb: number; audible: boolean }[] = [];
  $effect(() => {
    const e = engine;
    const o = editor.open;
    if (!e || !o) {
      appliedLanes = [];
      return;
    }
    const audible = editor.audible;
    editor.model.lanes.forEach((l, i) => {
      const t = o.tracks[i];
      if (!t) return;
      const aud = audible[i] ?? false;
      const prev = appliedLanes[i];
      if (prev && prev.gainDb === l.gain_db && prev.audible === aud) return;
      appliedLanes[i] = { gainDb: l.gain_db, audible: aud };
      e.setTrack(t.index, { gainDb: l.gain_db, audible: aud });
    });
  });

  $effect(() => {
    const e = engine;
    if (!e) return;
    const r = editor.range;
    e.setRange(r.in_s, r.out_s, editor.loop);
  });

  $effect(() => {
    const e = engine;
    const o = editor.open;
    if (!e || !o) return;
    editor.peaks.forEach((p, i) => {
      const t = o.tracks[i];
      if (t && p.state === 'ready') e.setPeaks(t.index, p.value.values, p.value.per_second);
    });
  });

  // Video log lines when no engine is listening yet (it reports what happens after it starts).
  function onVideoMeta() {
    if (!engine && video) log('loadedmetadata', 'video', `${video.videoWidth}x${video.videoHeight} ${video.duration.toFixed(3)} s`);
  }
  function onVideoError() {
    if (engine || !video) return;
    const msg = video.error?.message || `media error ${video.error?.code ?? '?'}`;
    log('error', 'video', msg);
    editor.mediaError = msg;
  }

  // ---------------------------------------------------------------------------------------------
  // Actions

  const playheadTime = () => (engine ? engine.frame / editor.fps : lastT);
  const seek = (t: number) => engine?.seek(t);
  const pause = () => engine?.pause();

  function seekBy(seconds: number) {
    if (!engine) return;
    seek(Math.max(0, Math.min(editor.duration, engine.currentTime + seconds)));
  }

  function toggleFullscreen() {
    if (document.fullscreenElement) void document.exitFullscreen();
    else void previewEl?.requestFullscreen().catch(() => {});
  }

  /** An arrow key is held in crop mode: what it does is one undo step. */
  let nudging = false;
  const ARROWS: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };

  /** Crop mode's keys; false for any other key. Ctrl resizes, Shift takes larger steps. */
  function cropKey(e: KeyboardEvent): boolean {
    const arrow = ARROWS[e.key];
    if (arrow) {
      const step = e.shiftKey ? 20 : 2;
      nudging = true;
      editor.begin();
      editor.nudgeCrop(arrow[0] * step, arrow[1] * step, e.ctrlKey);
      return true;
    }
    const onControl = e.target instanceof Element && e.target.closest('button, a, input') !== null;
    if (e.key === 'Enter' && !onControl) {
      editor.toggleCropping();
      return true;
    }
    return false;
  }

  function endNudge() {
    if (nudging) editor.end();
    nudging = false;
  }

  function nudgeGain(delta: number) {
    const lane = editor.model.lanes[editor.focusLane];
    if (lane) editor.setGain(editor.focusLane, lane.gain_db + delta);
  }

  // Space plays and pauses wherever the focus is, so it is taken before any control sees it
  // (Enter presses a focused button). It is a space only where text is typed; in a number field it
  // takes the number and plays. A card over the window keeps its keys.
  function onkeydowncapture(e: KeyboardEvent) {
    if (e.key !== ' ' || e.ctrlKey || e.altKey || e.metaKey) return;
    const el = e.target;
    if (el instanceof Element && el.closest('dialog')) return;
    if (isNumberField(el)) el.blur();
    else if (isTextField(el)) return;
    e.preventDefault();
    e.stopPropagation();
    if (!e.repeat && editor.open) engine?.toggle();
  }

  // A control used with the mouse gives the focus back, so the next key is the editor's: the
  // arrows step frames after a gain slider was dragged. Popovers and cards keep theirs.
  function onpointerup() {
    const el = document.activeElement;
    if (!(el instanceof HTMLElement) || el.closest('[popover], dialog')) return;
    if (el.matches('button, input[type="checkbox"], [role="slider"]')) el.blur();
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.defaultPrevented || e.altKey || e.metaKey) return;
    const key = e.key;
    if (key === 'Enter' && isNumberField(e.target)) {
      e.target.blur(); // the number is taken; the next key is the editor's
      return;
    }
    if (key === 'Enter' && e.target instanceof HTMLInputElement && e.target.type === 'checkbox') {
      e.preventDefault();
      e.target.click();
      return;
    }
    const lower = key.length === 1 ? key.toLowerCase() : key;
    const ctrl = e.ctrlKey;

    if (key === 'Escape') {
      e.preventDefault();
      if (document.fullscreenElement) return;
      // While exporting: "Stop this export?"; else crop mode ends, then the panel closes, then the
      // editor is left.
      if (exportPanel.phase === 'running') exportPanel.askStop();
      else if (cropping) editor.toggleCropping();
      else if (editor.exportOpen) exportPanel.close();
      else nav.go('clips');
      return;
    }
    // Ctrl+E also from the file name field (it toggles the panel, or asks to stop an export).
    if (ctrl && lower === 'e' && !e.shiftKey) {
      e.preventDefault();
      if (editor.open && !editor.ffmpegMissing) exportPanel.toggle();
      return;
    }
    // Ctrl+S opens the card that saves the trim and the crop (or the header says why it cannot).
    if (ctrl && lower === 's' && !e.shiftKey) {
      e.preventDefault();
      if (!e.repeat) clipSave.ask();
      return;
    }
    // Ctrl+Z in the export file name undoes the typing, not an edit.
    const inPanelField = isTextField(e.target) && (e.target as HTMLElement).closest('#export-panel') !== null;
    if (ctrl && lower === 'z' && !inPanelField) {
      e.preventDefault();
      if (e.shiftKey) editor.redo();
      else editor.undo();
      return;
    }
    if (isTextField(e.target)) return;
    if (cropping && cropKey(e)) {
      e.preventDefault();
      return;
    }
    if (ctrl) {
      if (lower === 'y') {
        e.preventDefault();
        editor.redo();
      }
      return;
    }
    if (!editor.open) return;

    let handled = true;
    switch (lower) {
      case 'k':
        if (!e.repeat) engine?.toggle();
        break;
      case 'ArrowLeft':
        if (e.shiftKey) seekBy(-1);
        else engine?.step(-1);
        break;
      case 'ArrowRight':
        if (e.shiftKey) seekBy(1);
        else engine?.step(1);
        break;
      case 'j':
        seekBy(-5);
        break;
      case 'l':
        seekBy(5);
        break;
      case 'Home':
        seek(editor.range.in_s);
        break;
      case 'End':
        seek(editor.range.out_s);
        break;
      case 'i':
        editor.setIn(playheadTime());
        break;
      case 'o':
        editor.setOut(playheadTime());
        break;
      case 'x':
        editor.clearTrim();
        break;
      case 'c':
        if (!e.repeat) editor.toggleCropping();
        break;
      case '1':
      case '2':
      case '3': {
        const lane = Number(lower) - 1;
        if (lane < editor.model.lanes.length) editor.focusLane = lane;
        break;
      }
      case 'm':
        editor.toggleMute(editor.focusLane);
        break;
      case 's':
        editor.toggleSolo(editor.focusLane);
        break;
      case 'ArrowUp':
        nudgeGain(e.shiftKey ? 0.1 : 1);
        break;
      case 'ArrowDown':
        nudgeGain(e.shiftKey ? -0.1 : -1);
        break;
      case '\\':
        editor.fitClip();
        break;
      case 'z':
        editor.fitSelection();
        break;
      case 'f':
        toggleFullscreen();
        break;
      default:
        handled = false;
    }
    if (handled) e.preventDefault();
  }

  // The `editor-export` mock scenario opens the clip with the export panel open (dev only).
  if (import.meta.env.DEV && new URLSearchParams(location.search).get('mock') === 'editor-export') {
    let shown = false;
    $effect(() => {
      if (shown || !editor.open || editor.ffmpegMissing) return;
      shown = true;
      untrack(() => (editor.exportOpen = true));
    });
  }

  const devMediaMissing = $derived(editor.error?.code === 'dev_media_missing');
</script>

<svelte:window {onkeydowncapture} {onkeydown} onkeyup={endNudge} onblur={endNudge} {onpointerup} />

<section class="editor" aria-label="Editor">
  <div class="main">
    {#if devMediaMissing}
      <NoticeBar tone="err" message="Missing test media. Run npm run dev:media in apps/ui, then reload." />
    {:else if editor.error}
      <NoticeBar tone="err" message="Could not open clip: {editor.error.message}" />
    {:else if editor.mediaError}
      <NoticeBar tone="err" message="Could not play clip: {editor.mediaError}" />
    {:else if editor.ffmpegMissing}
      <NoticeBar
        message="FFmpeg not found. Audio preview and export are unavailable."
        action="Locate…"
        onaction={() => nav.go('settings', 'general')}
      />
    {:else if editor.fallback}
      <NoticeBar message="Basic audio preview active: gain boosts above 0 dB will still apply on export." />
    {/if}
    {#if frozen && !editor.error}
      <NoticeBar message={FROZEN_NOTICE} action={FIX_ACTION} onaction={() => cards.show('fullscreen-fix')} />
    {/if}

    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions:
         Space and K do the same from the keyboard. -->
    <div
      class="preview"
      bind:this={previewEl}
      bind:clientWidth={boxW}
      bind:clientHeight={boxH}
      onclick={() => {
        if (!cropping) engine?.toggle();
      }}
    >
      <div class="picture" style={layout ? rectStyle(layout.frame) : 'inset:0'}>
        {#if videoUrl}
          <video
            bind:this={video}
            src={videoUrl}
            style={layout ? rectStyle(layout.video) : 'inset:0;width:100%;height:100%'}
            preload="auto"
            muted
            playsinline
            disablepictureinpicture
            onloadedmetadata={onVideoMeta}
            onerror={onVideoError}
          ></video>
        {/if}
      </div>
      {#if cropping && layout}
        <CropLayer rect={layout.frame} />
      {/if}
      {#if cropping}
        <div class="crop-slot" bind:clientHeight={barH}><CropBar /></div>
      {/if}
    </div>

    <div class="timeline-card">
      <Transport
        bind:this={transport}
        disabled={!engine}
        toIn={() => seek(editor.range.in_s)}
        toOut={() => seek(editor.range.out_s)}
        step={(n) => engine?.step(n)}
        toggle={() => engine?.toggle()}
      />
      <Timeline bind:this={timeline} {seek} playhead={playheadTime} {pause} />
      <EditorFooter />
    </div>

    {#if batchExport.kind === 'share' && batchExport.phase !== 'idle'}
      <div class="share-slot" style:--crop-room={cropping ? `${barH}px` : '0px'} out:barOut>
        <FloatingBar label="Share"><JobStatus onfailures={() => cards.show('export-failures')} /></FloatingBar>
      </div>
    {/if}
  </div>
  {#if editor.exportOpen}
    <ExportPanel />
  {/if}
</section>

<style>
  /* 6.1: padding 0 12 12; the cards 8 apart. The export panel's card (7) sits at the right,
     8 px from the cards, which narrow to make room. Notice banners sit inside the padding. */
  .editor {
    display: flex;
    gap: var(--ed-card-gap);
    height: 100%;
    min-height: 0;
    padding: 0 var(--ed-pad) var(--ed-pad);
  }

  .main {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: var(--ed-card-gap);
    flex: 1;
    min-width: 0;
    min-height: 0;
  }

  /* The bar of a share (5.6): centered over the bottom of the preview; only the bar itself takes
     the pointer. */
  .share-slot {
    position: absolute;
    left: var(--s-16);
    right: var(--s-16);
    bottom: calc(var(--ed-timeline-h) + var(--ed-card-gap) + var(--s-16) + var(--crop-room));
    display: flex;
    justify-content: center;
    pointer-events: none;
  }

  .share-slot > :global(*) {
    pointer-events: auto;
  }

  /* The preview card: what is left, at least 200 px; its corners clip the video. */
  .preview {
    position: relative;
    flex: 1;
    min-height: var(--ed-preview-min);
    border-radius: var(--r-3);
    background: var(--bg-video);
    overflow: hidden;
  }

  /* What is shown of the video: its crop, or all of it. */
  .picture {
    position: absolute;
    overflow: hidden;
  }

  /* The bar of crop mode, under the picture. */
  .crop-slot {
    position: absolute;
    left: var(--ed-crop-pad);
    right: var(--ed-crop-pad);
    bottom: var(--ed-crop-bar-gap);
    display: flex;
    justify-content: center;
    container: crop-slot / inline-size;
  }

  video {
    position: absolute;
    object-fit: contain;
    background: var(--bg-video);
  }

  /* The timeline card: transport 48, lanes 240, footer 28. */
  .timeline-card {
    display: flex;
    flex-direction: column;
    height: var(--ed-timeline-h);
    flex: none;
    border-radius: var(--r-3);
    background: var(--bg-1);
  }
</style>
