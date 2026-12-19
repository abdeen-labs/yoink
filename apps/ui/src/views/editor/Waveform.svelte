<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- An audio lane's body (ui-spec 6.2): the waveform as mirrored rounded bars on a canvas,
     redrawn only when its inputs change. In the track color; --fg-3 when muted or silenced by a
     solo; an empty track is a row of --fg-3 dots with "Silent"; until the peaks arrive, a row of
     --line-2 dots. -->
<script lang="ts">
  import type { PeaksDto, TrackRole } from '../../lib/api';
  import { tokenPx, tokenString } from '../../lib/ui/tokens';
  import { drawWaveform } from './timeline';

  interface Props {
    role: TrackRole | 'other';
    /** null while loading or without FFmpeg: only the dots. */
    peaks: PeaksDto | null;
    /** The track has no samples. */
    empty: boolean;
    /** Linear gain applied to the drawn amplitude. */
    gain: number;
    audible: boolean;
    start: number;
    pps: number;
    width: number;
    height: number;
  }

  let { role, peaks, empty, gain, audible, start, pps, width, height }: Props = $props();

  let canvas: HTMLCanvasElement | undefined = $state();

  const COLOR: Record<TrackRole | 'other', `--${string}`> = {
    game: '--track-game',
    comms: '--track-comms',
    mic: '--track-mic',
    other: '--fg-1',
  };

  // The only redraw: runs when the peaks, gain, audibility, view or size change.
  // Uses cached token lookups so zooming, scrolling and gain drags never force style recalcs.
  $effect(() => {
    if (!canvas || width <= 0 || height <= 0) return;
    const loading = !empty && !peaks;
    const color: `--${string}` = empty || !audible ? '--fg-3' : loading ? '--line-2' : COLOR[role];
    drawWaveform(canvas, width, height, empty ? null : peaks, { start, pps }, gain, {
      color: tokenString(color),
      clip: tokenString(audible ? '--err' : '--fg-3'),
      bar: tokenPx('--ed-bar-w'),
      gap: tokenPx('--ed-bar-gap'),
      min: tokenPx('--ed-bar-min'),
      pad: tokenPx('--ed-wave-pad'),
    });
  });
</script>

<div class="wave">
  <canvas bind:this={canvas} style:width="{width}px" style:height="{height}px" aria-hidden="true"></canvas>
  {#if empty}<span class="silent small">Silent</span>{/if}
</div>

<style>
  .wave {
    position: relative;
    height: 100%;
    overflow: hidden;
  }

  canvas {
    display: block;
  }

  /* "Silent" at the left of the body, over the dots, on the well's color. */
  .silent {
    position: absolute;
    left: var(--s-8);
    top: 50%;
    transform: translateY(-50%);
    padding: 0 var(--s-4);
    background: var(--bg-0);
    color: var(--fg-2);
  }
</style>
