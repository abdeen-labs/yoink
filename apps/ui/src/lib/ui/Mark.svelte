<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The mark (ui-spec 2.5): a little flying saucer with its beam on, the shapes of
  docs/design/mark.svg, in --accent unless `color` says otherwise. The dome's edge and the three
  lights are cut out of it, so whatever is behind the mark shows through them. `beam={false}` is
  the saucer alone in the middle of the box, as the tray shows it while the recorder is paused. Decoration: always
  aria-hidden. `pop()` plays the mark pop once: the beam snaps up into the saucer, the saucer hops
  and swells, and both settle.
-->
<script lang="ts">
  import { reducedMotion, tokenMs, tokenString } from './tokens';

  interface Props {
    /** Size: a CSS length from the tokens (`var(--brand-mark)`), or pixels. Default 16 px. */
    size?: number | string;
    /** Fill color, a color token such as `var(--fg-2)` (default `var(--accent)`). */
    color?: string | undefined;
    /** The beam under the saucer (default on). */
    beam?: boolean;
  }

  let { size = 'var(--mark-s)', color, beam = true }: Props = $props();
  const length = $derived(typeof size === 'number' ? `${size}px` : size);
  // The beam's fade and the cuts are found by ids, which must be this mark's own.
  const uid = $props.id();
  let el: SVGSVGElement | undefined = $state();
  let craft: SVGGElement | undefined = $state();
  let ray: SVGPathElement | undefined = $state();

  /** The mark pop, once. Does nothing under reduced motion or while a pop is running. */
  export function pop(): void {
    if (!el || !craft || reducedMotion() || el.getAnimations({ subtree: true }).length > 0) return;
    const duration = tokenMs('--t-pop');
    const spring = tokenString('--ease-spring');
    // A length in a transform on a shape of the drawing is in units of its 24-unit box.
    const up = `translateY(-${tokenString('--mark-pop-rise')}px) scale(${tokenString('--mark-pop-scale')})`;
    const short = `scaleY(${tokenString('--mark-pop-beam')})`;
    craft.animate(
      [{ transform: 'none', easing: tokenString('--ease') }, { transform: up, offset: 0.45, easing: spring }, { transform: 'none' }],
      { duration },
    );
    ray?.animate(
      [
        { transform: 'none', easing: tokenString('--ease') },
        { transform: short, offset: 0.35 },
        { transform: short, offset: 0.5, easing: spring },
        { transform: 'none' },
      ],
      { duration },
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
  <defs>
    <linearGradient id="{uid}-beam" x1="0" y1="0" x2="0" y2="1">
      <stop class="from" offset="0" />
      <stop class="to" offset="1" />
    </linearGradient>
    <!-- White keeps the saucer, black cuts it: the dome's edge (a 1-unit line) and the lights. -->
    <mask id="{uid}-cuts" maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24">
      <rect width="24" height="24" fill="white" />
      <path
        d="M6.38 5.9A6 6 0 0 0 6 8A6 1.7 0 0 0 18 8A6 6 0 0 0 17.62 5.9"
        fill="none"
        stroke="black"
        stroke-width="1"
        stroke-linecap="round"
      />
      <circle cx="4.7" cy="9.8" r="0.95" fill="black" />
      <circle cx="12" cy="11.2" r="0.95" fill="black" />
      <circle cx="19.3" cy="9.8" r="0.95" fill="black" />
    </mask>
  </defs>
  <g bind:this={craft} class="craft">
    {#if beam}
      <path bind:this={ray} class="ray" d="M8.3 11.2L15.7 11.2L20.6 24L3.4 24Z" fill="url(#{uid}-beam)" />
    {/if}
    <!-- With the beam off the saucer sits in the middle of the box. -->
    <g mask="url(#{uid}-cuts)" transform={beam ? undefined : 'translate(0 4.9)'}>
      <path d="M6 8A6 6 0 0 1 18 8Z" />
      <ellipse cx="12" cy="8.8" rx="10.5" ry="3.4" />
    </g>
  </g>
</svg>

<style>
  /* The pop's hop and swell reach past the box. */
  .mark {
    flex: none;
    overflow: visible;
    fill: var(--mark-color, var(--accent));
  }

  /* The saucer and its beam hop and swell about the middle of the box. */
  .craft {
    transform-origin: center;
  }

  /* The beam shortens toward the saucer. */
  .ray {
    transform-box: fill-box;
    transform-origin: top;
  }

  .from,
  .to {
    stop-color: var(--mark-color, var(--accent));
    stop-opacity: var(--mark-beam-opacity);
  }

  .to {
    stop-opacity: 0;
  }
</style>
