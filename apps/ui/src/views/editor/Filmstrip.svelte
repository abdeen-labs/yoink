<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The video lane's body: filmstrip tiles at the clip's aspect ratio, each showing the frame at
     the time under its left edge (from the filmstrip sprite). -->
<script lang="ts">
  import type { FilmstripInfo } from '../../lib/api';

  interface Props {
    /** null while it is made (or without FFmpeg): the lane stays empty. */
    strip: FilmstripInfo | null;
    url: string | null;
    aspect: number;
    start: number;
    pps: number;
    width: number;
    height: number;
  }

  let { strip, url, aspect, start, pps, width, height }: Props = $props();

  const tileW = $derived(Math.max(1, Math.round(height * aspect)));
  const tiles = $derived.by(() => {
    if (!strip || !url || width <= 0) return [];
    const n = Math.ceil(width / tileW);
    const out: { x: number; index: number }[] = [];
    for (let i = 0; i < n; i++) {
      const t = start + (i * tileW) / pps;
      out.push({ x: i * tileW, index: Math.max(0, Math.min(strip.tiles - 1, Math.floor(t / strip.interval_s + 1e-6))) });
    }
    return out;
  });
</script>

<div class="strip" aria-hidden="true">
  {#each tiles as tile (tile.x)}
    <div
      class="tile"
      style:left="{tile.x}px"
      style:width="{tileW}px"
      style:background-image="url('{url}')"
      style:background-size="{(strip?.tiles ?? 1) * tileW}px {height}px"
      style:background-position="{-tile.index * tileW}px 0"
    ></div>
  {/each}
</div>

<style>
  .strip {
    position: relative;
    height: 100%;
    background: var(--bg-1);
    overflow: hidden;
  }

  .tile {
    position: absolute;
    top: 0;
    bottom: 0;
    background-repeat: no-repeat;
  }
</style>
