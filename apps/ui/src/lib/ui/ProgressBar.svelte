<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The export progress bar (ui-spec 7.1), in the editor's export panel and the library's
     selection bar (5.5): a 10 px pill on --bg-4 filled in --accent, the width following with a
     200 ms linear transition, and a sparkle riding on the leading end of the fill, outlined in
     the color of what the bar stands on (--bg-1, or --bg-2 when `raised`). -->
<script lang="ts">
  import { SPARK_PATH } from './Spark.svelte';

  interface Props {
    /** 0..1. */
    fraction: number;
    /** Accessible name. */
    label: string;
    /** The bar stands on --bg-2 (a popover or a floating bar) instead of a card. */
    raised?: boolean;
  }

  let { fraction, label, raised = false }: Props = $props();

  const f = $derived(Number.isFinite(fraction) ? Math.min(1, Math.max(0, fraction)) : 0);
</script>

<div
  class={['bar', { raised }]}
  role="progressbar"
  aria-label={label}
  aria-valuemin={0}
  aria-valuemax={100}
  aria-valuenow={Math.floor(f * 100)}
>
  <div class="fill" style:width={`${f * 100}%`}>
    <svg class="rider" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path class="outline" d={SPARK_PATH} />
      <path class="spark" d={SPARK_PATH} />
    </svg>
  </div>
</div>

<style>
  .bar {
    height: var(--export-bar-h);
    border-radius: var(--r-pill);
    background: var(--bg-4);
  }

  .fill {
    position: relative;
    height: 100%;
    border-radius: var(--r-pill);
    background: var(--accent);
    transition: width var(--export-bar-t) linear;
  }

  /* The sparkle at 18 px, centered on the fill's leading end, with a 2 px outline. */
  .rider {
    position: absolute;
    top: 50%;
    right: 0;
    width: var(--progress-mark);
    height: var(--progress-mark);
    overflow: visible;
    transform: translate(50%, -50%);
  }

  .rider path {
    stroke-linejoin: round;
    vector-effect: non-scaling-stroke;
  }

  .outline {
    fill: var(--bg-1);
    stroke: var(--bg-1);
    stroke-width: calc(var(--export-mark-stroke) + 2 * var(--export-mark-outline));
  }

  .raised .outline {
    fill: var(--bg-2);
    stroke: var(--bg-2);
  }

  .spark {
    fill: var(--accent);
    stroke: var(--accent);
    stroke-width: var(--export-mark-stroke);
  }
</style>
