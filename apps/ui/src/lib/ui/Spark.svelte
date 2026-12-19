<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A sparkle (ui-spec 2.5): the soft four-pointed star of docs/design/spark.svg, same path, in
  --accent unless `color` says otherwise. It stands for a moment worth keeping: the one the buddy
  carries off, a piece of confetti, the picture of a clip that has no thumbnail, the rider on the
  export bar. Decoration: always aria-hidden.
-->
<script lang="ts" module>
  /** The sparkle's outline in its 24-unit box (docs/design/spark.svg). */
  export const SPARK_PATH = 'M12 2.5 Q14.32 9.68 21.5 12 Q14.32 14.32 12 21.5 Q9.68 14.32 2.5 12 Q9.68 9.68 12 2.5Z';
</script>

<script lang="ts">
  interface Props {
    /** Size: a CSS length from the tokens (`var(--confetti-spark)`), or pixels. Default 16 px. */
    size?: number | string;
    /** Fill color, a color token such as `var(--bg-3)` (default `var(--accent)`). */
    color?: string | undefined;
  }

  let { size = 'var(--mark-s)', color }: Props = $props();
  const length = $derived(typeof size === 'number' ? `${size}px` : size);
</script>

<svg
  class="spark"
  viewBox="0 0 24 24"
  aria-hidden="true"
  focusable="false"
  style:width={length}
  style:height={length}
  style:--spark-color={color}
>
  <path d={SPARK_PATH} stroke-width="2.6" stroke-linejoin="round" />
</svg>

<style>
  .spark {
    flex: none;
  }

  path {
    fill: var(--spark-color, var(--accent));
    stroke: var(--spark-color, var(--accent));
  }
</style>
