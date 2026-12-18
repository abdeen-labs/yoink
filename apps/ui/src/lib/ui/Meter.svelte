<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts" module>
  // Peak hold: the tick stays at the highest level for --t-peak-hold, then falls at FALL_DB_S.
  // One requestAnimationFrame loop serves every meter that has a peak above its level, and
  // stops as soon as none has.

  /** Scale floor and top, dBFS (linear in dB). */
  export const METER_MIN_DB = -60;
  export const METER_MAX_DB = 0;
  /** The last 1 dB before full scale is drawn in --err. */
  const HOT_DB = -1;
  /** Fall speed of the peak tick after the hold. */
  const FALL_DB_S = 24;

  interface Peaked {
    tick(now: number): boolean;
  }

  const active = new Set<Peaked>();
  let frame = 0;

  function loop(now: number) {
    for (const m of active) if (!m.tick(now)) active.delete(m);
    frame = active.size > 0 ? requestAnimationFrame(loop) : 0;
  }

  function wake(m: Peaked) {
    active.add(m);
    if (frame === 0) frame = requestAnimationFrame(loop);
  }

  function sleep(m: Peaked) {
    active.delete(m);
    if (active.size === 0 && frame !== 0) {
      cancelAnimationFrame(frame);
      frame = 0;
    }
  }

  export function dbToFraction(db: number): number {
    if (!(db > METER_MIN_DB)) return 0;
    return Math.min(1, (db - METER_MIN_DB) / (METER_MAX_DB - METER_MIN_DB));
  }
</script>

<script lang="ts">
  import { onDestroy } from 'svelte';
  import { tokenMs } from './tokens';

  interface Props {
    orientation?: 'horizontal' | 'vertical';
    /** Bar colour: a track colour, or neutral (--fg-1) for the master mix. */
    tone?: 'game' | 'comms' | 'mic' | 'neutral';
    /** Accessible name, such as `Game level`. */
    label: string;
  }

  let { orientation = 'horizontal', tone = 'neutral', label }: Props = $props();

  let fill: HTMLDivElement | undefined;
  let peakEl: HTMLDivElement | undefined;

  let level = METER_MIN_DB;
  let peak = METER_MIN_DB;
  let peakAt = 0;
  let lastTick = 0;

  // Written straight to the DOM: no component state changes, so nothing re-renders.
  function draw() {
    if (!fill || !peakEl) return;
    const f = dbToFraction(level);
    const cut = `${((1 - f) * 100).toFixed(2)}%`;
    // Rounded at the moving end too: the bar is a pill however full it is.
    fill.style.clipPath =
      orientation === 'horizontal' ? `inset(0 ${cut} 0 0 round var(--r-pill))` : `inset(${cut} 0 0 0 round var(--r-pill))`;
    const p = dbToFraction(peak);
    if (p <= 0) {
      peakEl.style.visibility = 'hidden';
    } else {
      peakEl.style.visibility = 'visible';
      const pos = `${(p * 100).toFixed(2)}%`;
      if (orientation === 'horizontal') peakEl.style.left = pos;
      else peakEl.style.bottom = pos;
      peakEl.classList.toggle('hot', peak > HOT_DB);
    }
  }

  const peaked: Peaked = {
    tick(now: number): boolean {
      const hold = tokenMs('--t-peak-hold');
      if (now - peakAt > hold) {
        const dt = lastTick > 0 ? (now - lastTick) / 1000 : 0;
        peak = Math.max(level, peak - FALL_DB_S * dt);
      }
      lastTick = now;
      draw();
      return peak > level;
    },
  };

  /** Shows a level in dBFS (anything at or below -60 is empty). Cheap; call at any rate. */
  export function set(db: number): void {
    level = Number.isFinite(db) ? Math.min(METER_MAX_DB, Math.max(METER_MIN_DB, db)) : METER_MIN_DB;
    const now = performance.now();
    if (level >= peak) {
      peak = level;
      peakAt = now;
      sleep(peaked);
    } else {
      lastTick = now;
      wake(peaked);
    }
    draw();
  }

  /** Empties the meter and drops the peak at once. */
  export function reset(): void {
    level = METER_MIN_DB;
    peak = METER_MIN_DB;
    sleep(peaked);
    draw();
  }

  onDestroy(() => sleep(peaked));
</script>

<div class="meter {orientation} {tone}" role="img" aria-label={label}>
  <div class="fill" bind:this={fill}>
    <div class="main"></div>
    <div class="hot-zone"></div>
  </div>
  <div class="peak" bind:this={peakEl}></div>
</div>

<style>
  .meter {
    --bar: var(--fg-1);
    position: relative;
    overflow: hidden;
    border-radius: var(--r-pill);
    background: var(--bg-4);
    flex: none;
  }

  .game {
    --bar: var(--track-game);
  }

  .comms {
    --bar: var(--track-comms);
  }

  .mic {
    --bar: var(--track-mic);
  }

  .horizontal {
    width: 100%;
    height: var(--meter-thickness);
  }

  .vertical {
    width: var(--meter-thickness);
    height: 100%;
  }

  .fill {
    position: absolute;
    inset: 0;
    clip-path: inset(0 100% 0 0);
  }

  .vertical .fill {
    clip-path: inset(100% 0 0 0);
  }

  .main,
  .hot-zone {
    position: absolute;
  }

  /* -60..-1 dB in the bar colour, -1..0 dB in --err (1/60 of the length). */
  .horizontal .main {
    inset: 0 calc(100% / 60) 0 0;
    background: var(--bar);
  }

  .horizontal .hot-zone {
    top: 0;
    bottom: 0;
    right: 0;
    width: calc(100% / 60);
    background: var(--err);
  }

  .vertical .main {
    inset: calc(100% / 60) 0 0 0;
    background: var(--bar);
  }

  .vertical .hot-zone {
    left: 0;
    right: 0;
    top: 0;
    height: calc(100% / 60);
    background: var(--err);
  }

  .peak {
    position: absolute;
    visibility: hidden;
    border-radius: var(--r-pill);
    background: var(--bar);
  }

  .horizontal .peak {
    top: 0;
    bottom: 0;
    width: var(--peak-tick);
    margin-left: calc(var(--peak-tick) * -1);
  }

  .vertical .peak {
    left: 0;
    right: 0;
    height: var(--peak-tick);
  }

  .peak:global(.hot) {
    background: var(--err);
  }
</style>
