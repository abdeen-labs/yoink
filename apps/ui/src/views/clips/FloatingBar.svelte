<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A pill floating over a view (ui-spec 5.5, 5.6): the library's selection bar, and the bar of a
  share in the editor. The view places it; the pill rises into place once as it appears, and leaves
  with `barOut` on the element that places it.
-->
<script lang="ts">
  import '../../styles/tokens-clips.css';
  import type { Snippet } from 'svelte';

  interface Props {
    label: string;
    onkeydown?: ((e: KeyboardEvent) => void) | undefined;
    el?: HTMLDivElement | undefined;
    children: Snippet;
  }

  let { label, onkeydown, el = $bindable(), children }: Props = $props();
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions (keys that bubble from its buttons) -->
<div class="bar" bind:this={el} role="region" aria-label={label} {onkeydown}>
  {@render children()}
</div>

<style>
  /* --bg-2, the popover border and shadow, padding 8, parts 8 apart. */
  .bar {
    display: flex;
    align-items: center;
    gap: var(--clips-bar-gap);
    max-width: 100%;
    height: var(--clips-bar-h);
    padding: 0 var(--clips-bar-pad);
    border: var(--hairline) solid var(--line-2);
    border-radius: var(--r-pill);
    background: var(--bg-2);
    box-shadow: var(--shadow-float);
    box-sizing: border-box;
    animation: rise var(--t-panel) var(--ease-spring);
  }

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(var(--clips-bar-rise));
    }
  }
</style>
