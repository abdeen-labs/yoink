<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- An audio lane's body: the waveform on a canvas, redrawn only when its inputs change. -->
<script lang="ts">
  import type { PeaksDto, TrackRole } from '../../lib/api';
  import { drawWaveform } from './timeline';

  interface Props {
    role: TrackRole | 'other';
    /** null while loading or without FFmpeg: only the centre line. */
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

  const COLOUR: Record<TrackRole | 'other', string> = {
    game: '--track-game',
    comms: '--track-comms',
    mic: '--track-mic',
    other: '--fg-1',
  };

  // The only redraw: runs when the peaks, gain, audibility, view or size change.
  $effect(() => {
    if (!canvas || width <= 0 || height <= 0) return;
    const css = getComputedStyle(canvas);
    const v = (name: string) => css.getPropertyValue(name).trim();
    drawWaveform(canvas, width, height, empty ? null : peaks, { start, pps }, gain, {
      colour: v(audible ? COLOUR[role] : '--fg-3'),
      clip: v(audible ? '--err' : '--fg-3'),
      line: v('--line-1'),
      opacity: parseFloat(v('--waveform-opacity')) || 1,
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
    background: var(--bg-1);
    overflow: hidden;
  }

  canvas {
    display: block;
  }

  .silent {
    position: absolute;
    left: var(--s-8);
    top: 0;
    bottom: 0;
    display: flex;
    align-items: center;
    color: var(--fg-2);
  }
</style>
