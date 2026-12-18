<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The buddy (ui-spec 2.5): the mark with a face. The drawings of docs/design/buddy-*.svg, same
  path data; their colours are the tokens with the same values (#FFD23F --accent, #FF8CC0
  --candy-1, #2B1F00 --accent-ink). Used at 32 px and above. Always aria-hidden: the text beside
  it says what happened.
-->
<script lang="ts">
  import { MARK_PATH } from './Mark.svelte';

  interface Props {
    pose: 'hello' | 'yay' | 'oops' | 'sleepy';
    /** Size: a CSS length from the tokens (`var(--buddy-l)`), or pixels. */
    size?: number | string;
  }

  let { pose, size = 'var(--buddy-s)' }: Props = $props();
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
  <path class="body" d={MARK_PATH} stroke-width="2.6" stroke-linejoin="round" />
  <ellipse class="cheek" cx="8.9" cy="12.9" rx="0.9" ry="0.55" />
  <ellipse class="cheek" cx="15.1" cy="12.9" rx="0.9" ry="0.55" />
  {#if pose === 'hello'}
    <circle class="ink" cx="10.2" cy="11.5" r="0.85" />
    <circle class="ink" cx="13.8" cy="11.5" r="0.85" />
    <path class="line" d="M10.9 13.2Q12 14.3 13.1 13.2" stroke-width="0.8" />
  {:else if pose === 'yay'}
    <path class="line" d="M9.4 11.8Q10.2 10.6 11 11.8M13 11.8Q13.8 10.6 14.6 11.8" stroke-width="0.8" />
    <path class="ink mouth" d="M10.8 13Q12 15 13.2 13Z" stroke-width="0.4" stroke-linejoin="round" />
  {:else if pose === 'oops'}
    <circle class="ink" cx="10.2" cy="11.5" r="0.85" />
    <circle class="ink" cx="13.8" cy="11.5" r="0.85" />
    <ellipse class="ink" cx="12" cy="13.8" rx="0.7" ry="0.8" />
  {:else}
    <path class="line" d="M9.4 11.6Q10.2 12.5 11 11.6M13 11.6Q13.8 12.5 14.6 11.6" stroke-width="0.8" />
    <path class="line" d="M11.3 13.5H12.7" stroke-width="0.8" />
  {/if}
</svg>

<style>
  .buddy {
    flex: none;
  }

  .body {
    fill: var(--accent);
    stroke: var(--accent);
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
