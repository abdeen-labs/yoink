<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The mark (ui-spec 2.5): the soft four-pointed sparkle of docs/design/mark.svg, same path, in
  --accent unless `color` says otherwise. Decoration: always aria-hidden. `pop()` plays the mark
  pop once (a quarter turn while growing to 1.35 times its size and back).
-->
<script lang="ts" module>
  /** The mark's outline in its 24-unit box (docs/design/mark.svg). */
  export const MARK_PATH = 'M12 2.5 Q14.32 9.68 21.5 12 Q14.32 14.32 12 21.5 Q9.68 14.32 2.5 12 Q9.68 9.68 12 2.5Z';
</script>

<script lang="ts">
  import { reducedMotion, tokenMs, tokenString } from './tokens';

  interface Props {
    /** Size: a CSS length from the tokens (`var(--brand-mark)`), or pixels. Default 16 px. */
    size?: number | string;
    /** Fill colour, a colour token such as `var(--fg-2)` (default `var(--accent)`). */
    color?: string | undefined;
  }

  let { size = 'var(--mark-s)', color }: Props = $props();
  const length = $derived(typeof size === 'number' ? `${size}px` : size);
  let el: SVGSVGElement | undefined = $state();

  /** The mark pop, once. Does nothing under reduced motion or while a pop is running. */
  export function pop(): void {
    if (!el || reducedMotion() || el.getAnimations().length > 0) return;
    const turn = parseFloat(tokenString('--mark-pop-turn'));
    const scale = tokenString('--mark-pop-scale');
    el.animate(
      [
        { transform: 'none' },
        { transform: `rotate(${turn / 2}deg) scale(${scale})` },
        { transform: `rotate(${turn}deg)` },
      ],
      { duration: tokenMs('--t-pop'), easing: tokenString('--ease-spring') },
    );
  }
</script>

<svg
  bind:this={el}
  class="mark"
  viewBox="0 0 24 24"
  aria-hidden="true"
  focusable="false"
  style:width={length}
  style:height={length}
  style:--mark-color={color}
>
  <path d={MARK_PATH} stroke-width="2.6" stroke-linejoin="round" />
</svg>

<style>
  .mark {
    flex: none;
  }

  path {
    fill: var(--mark-color, var(--accent));
    stroke: var(--mark-color, var(--accent));
  }
</style>
