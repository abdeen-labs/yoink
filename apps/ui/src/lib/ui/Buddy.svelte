<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The buddy (ui-spec 2.5): a little flying saucer with a face on its dome, its beam on and a
  sparkle caught in it. The drawings of docs/design/buddy-*.svg, same path data; their colors
  are the tokens with the same values (#FFD23F --accent, #74B9FF --candy-3, #FF8CC0 --candy-1,
  #2B1F00 --accent-ink, #F7F3FF --fg-0). Used at 32 px and above. Always aria-hidden: the text
  beside it says what happened.
-->
<script lang="ts">
  interface Props {
    pose: 'hello' | 'yay' | 'oops' | 'sleepy';
    /** Size: a CSS length from the tokens (`var(--buddy-l)`), or pixels. */
    size?: number | string;
  }

  let { pose, size = 'var(--buddy-s)' }: Props = $props();
  // The beam's fade is a gradient, and a gradient is found by an id that must be this buddy's own.
  const uid = $props.id();
  const length = $derived(typeof size === 'number' ? `${size}px` : size);
</script>

<svg
  class="buddy"
  viewBox="0 0 24 24"
  aria-hidden="true"
  focusable="false"
  style:width={length}
  style:height={length}
>
  <defs>
    <linearGradient id="{uid}-beam" x1="0" y1="0" x2="0" y2="1">
      <stop class="beam-from" offset="0" />
      <stop class="beam-to" offset="1" />
    </linearGradient>
  </defs>
  <path d="M8.3 11.4L15.7 11.4L19.6 24L4.4 24Z" fill="url(#{uid}-beam)" />
  <!-- The sparkle of docs/design/spark.svg at 0.36 of its size, centered on (12, 18). -->
  <path
    class="body"
    d="M12 14.58Q12.835 17.165 15.42 18Q12.835 18.835 12 21.42Q11.165 18.835 8.58 18Q11.165 17.165 12 14.58Z"
    stroke-width="0.936"
    stroke-linejoin="round"
  />
  <ellipse class="body" cx="12" cy="8.8" rx="10.5" ry="3.4" />
  <!-- The dome: half a circle whose base curves forward over the brim. -->
  <path class="dome" d="M6 8A6 6 0 0 1 18 8A6 1.7 0 0 1 6 8Z" />
  <path class="shine" d="M7.7 6.3A4.6 4.6 0 0 1 10.1 3.7" stroke-width="0.7" />
  <circle class="light" cx="4.6" cy="9.6" r="0.75" />
  <circle class="light" cx="12" cy="11" r="0.75" />
  <circle class="light" cx="19.4" cy="9.6" r="0.75" />
  <ellipse class="cheek" cx="8.9" cy="7.5" rx="0.9" ry="0.55" />
  <ellipse class="cheek" cx="15.1" cy="7.5" rx="0.9" ry="0.55" />
  {#if pose === 'hello'}
    <circle class="ink" cx="10.2" cy="6.1" r="0.85" />
    <circle class="ink" cx="13.8" cy="6.1" r="0.85" />
    <path class="line" d="M10.9 7.8Q12 8.9 13.1 7.8" stroke-width="0.8" />
  {:else if pose === 'yay'}
    <path class="line" d="M9.4 6.4Q10.2 5.2 11 6.4M13 6.4Q13.8 5.2 14.6 6.4" stroke-width="0.8" />
    <path class="ink mouth" d="M10.8 7.6Q12 9.6 13.2 7.6Z" stroke-width="0.4" stroke-linejoin="round" />
  {:else if pose === 'oops'}
    <circle class="ink" cx="10.2" cy="6.1" r="0.85" />
    <circle class="ink" cx="13.8" cy="6.1" r="0.85" />
    <ellipse class="ink" cx="12" cy="8.3" rx="0.7" ry="0.8" />
  {:else}
    <path class="line" d="M9.4 6.2Q10.2 7.1 11 6.2M13 6.2Q13.8 7.1 14.6 6.2" stroke-width="0.8" />
    <path class="line" d="M11.3 8.1H12.7" stroke-width="0.8" />
  {/if}
</svg>

<style>
  .buddy {
    flex: none;
  }

  .beam-from,
  .beam-to {
    stop-color: var(--fg-0);
    stop-opacity: var(--buddy-beam-opacity);
  }

  .beam-to {
    stop-opacity: 0;
  }

  .body {
    fill: var(--accent);
    stroke: var(--accent);
  }

  ellipse.body {
    stroke: none;
  }

  .dome {
    fill: var(--candy-3);
  }

  .shine {
    fill: none;
    stroke: var(--fg-0);
    stroke-linecap: round;
    opacity: var(--buddy-shine-opacity);
  }

  .light {
    fill: var(--candy-1);
  }

  .cheek {
    fill: var(--candy-1);
    opacity: var(--buddy-cheek-opacity);
  }

  .ink {
    fill: var(--accent-ink);
  }

  .mouth {
    stroke: var(--accent-ink);
  }

  .line {
    fill: none;
    stroke: var(--accent-ink);
    stroke-linecap: round;
  }
</style>
