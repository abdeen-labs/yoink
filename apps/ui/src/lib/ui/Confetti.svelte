<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  Confetti (ui-spec 2.5): fourteen pieces, seven dots and seven sparkles in the six candy
  colours and the accent, fly outwards from this element's position over the upper half-circle,
  turning and fading, once over --t-confetti, and are then removed from the document. The
  directions and distances are a fixed table (no randomness). Nothing is rendered under reduced
  motion; no timer or animation outlives the run. Decoration: aria-hidden.
-->
<script lang="ts" module>
  interface Piece {
    /** Direction in degrees, counter-clockwise from the right: 0..180 is the upper half. */
    angle: number;
    /** Distance as a fraction of --confetti-reach (96 px): 40 to 96 px. */
    reach: number;
    /** Turn while flying, in degrees. */
    turn: number;
    kind: 'dot' | 'spark';
    colour: string;
  }

  const COLOURS = [
    'var(--candy-1)',
    'var(--candy-2)',
    'var(--candy-3)',
    'var(--candy-4)',
    'var(--candy-5)',
    'var(--candy-6)',
    'var(--accent)',
  ] as const;

  // Alternating dots and sparkles from right to left; each kind uses all seven colours once.
  const TABLE: readonly [number, number, number][] = [
    [8, 0.62, 160],
    [20, 0.94, -220],
    [33, 0.47, 200],
    [46, 1, -140],
    [58, 0.72, 250],
    [71, 0.5, -180],
    [84, 0.98, 120],
    [96, 0.58, -260],
    [109, 0.86, 190],
    [122, 0.42, -150],
    [134, 1, 230],
    [147, 0.66, -200],
    [160, 0.8, 140],
    [172, 0.52, -240],
  ];

  const PIECES: readonly Piece[] = TABLE.map(([angle, reach, turn], i) => ({
    angle,
    reach,
    turn,
    kind: i % 2 === 0 ? 'dot' : 'spark',
    colour: COLOURS[(i % 2 === 0 ? i / 2 : (i - 1) / 2 + 3) % COLOURS.length] ?? 'var(--accent)',
  }));
</script>

<script lang="ts">
  import { onMount, tick } from 'svelte';
  import Mark from './Mark.svelte';
  import { reducedMotion, tokenMs, tokenPx, tokenString } from './tokens';

  interface Props {
    /** Fire once as soon as it is mounted (the export panel's done state). */
    auto?: boolean;
    /** Called when a run has finished and the pieces are gone. */
    ondone?: () => void;
  }

  let { auto = false, ondone }: Props = $props();

  let running = $state(false);
  let host: HTMLSpanElement | undefined = $state();

  /** One run. Ignored while one is running, and under reduced motion. */
  export async function fire(): Promise<void> {
    if (running || reducedMotion()) return;
    running = true;
    await tick();
    const els = host ? [...host.querySelectorAll<HTMLElement>('.piece')] : [];
    const reach = tokenPx('--confetti-reach');
    const duration = tokenMs('--t-confetti');
    const easing = tokenString('--ease');
    const runs = els.map((el, i) => {
      const p = PIECES[i];
      if (!p) return Promise.resolve();
      const rad = (p.angle * Math.PI) / 180;
      const dx = Math.cos(rad) * p.reach * reach;
      const dy = -Math.sin(rad) * p.reach * reach;
      const anim = el.animate(
        [
          // The flight eases out; the fade runs linearly over the last 40 %.
          { transform: 'translate(-50%, -50%) scale(0.6)', opacity: 1, easing },
          { opacity: 1, offset: 0.6 },
          { transform: `translate(-50%, -50%) translate(${dx}px, ${dy}px) rotate(${p.turn}deg)`, opacity: 0 },
        ],
        { duration },
      );
      return anim.finished.then(
        () => undefined,
        () => undefined,
      );
    });
    await Promise.all(runs);
    running = false;
    ondone?.();
  }

  onMount(() => {
    if (auto) void fire();
  });
</script>

<span class="confetti" bind:this={host} aria-hidden="true">
  {#if running}
    {#each PIECES as p, i (i)}
      {#if p.kind === 'dot'}
        <span class="piece dot" style:background={p.colour}></span>
      {:else}
        <span class="piece spark"><Mark size="var(--confetti-spark)" color={p.colour} /></span>
      {/if}
    {/each}
  {/if}
</span>

<style>
  .confetti {
    position: relative;
    display: inline-block;
    width: 0;
    height: 0;
    pointer-events: none;
  }

  .piece {
    position: absolute;
    left: 0;
    top: 0;
    display: block;
    opacity: 0;
  }

  .dot {
    width: var(--confetti-dot);
    height: var(--confetti-dot);
    border-radius: var(--r-pill);
  }
</style>
