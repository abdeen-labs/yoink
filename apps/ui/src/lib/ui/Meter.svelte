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
    /** Bar color: a track color, or neutral (--fg-1) for the master mix. */
    tone?: 'game' | 'comms' | 'mic' | 'neutral';
    /** Accessible name, such as `Game level`. */
    label: string;
  }

  let { orientation = 'horizontal', tone = 'neutral', label }: Props = $props();

  let fill: HTMLDivElement | undefined;
  let peakWrap: HTMLDivElement | undefined;
  let peakEl: HTMLDivElement | undefined;

  let level = METER_MIN_DB;
  let peak = METER_MIN_DB;
  let peakAt = 0;
  let lastTick = 0;
  let drawnLevel = Number.NaN;
  let drawnPeak = Number.NaN;
  let drawnHot = false;

  // Written straight to the DOM with dirty tracking and GPU-composited transforms for the peak
  // tick: no component state changes, no layout invalidations, and zero work during silence or
  // peak hold.
  function draw() {
    if (!fill || !peakWrap || !peakEl) return;
    if (level !== drawnLevel) {
      drawnLevel = level;
      const f = dbToFraction(level);
      const cut = `${((1 - f) * 100).toFixed(2)}%`;
      // Rounded at the moving end too: the bar is a pill however full it is.
      fill.style.clipPath =
        orientation === 'horizontal' ? `inset(0 ${cut} 0 0 round var(--r-pill))` : `inset(${cut} 0 0 0 round var(--r-pill))`;
    }
    if (peak !== drawnPeak) {
      drawnPeak = peak;
      const p = dbToFraction(peak);
      if (p <= 0) {
        peakWrap.style.visibility = 'hidden';
      } else {
        peakWrap.style.visibility = 'visible';
        if (orientation === 'horizontal') {
          peakWrap.style.transform = `translateX(${((p - 1) * 100).toFixed(2)}%)`;
        } else {
          peakWrap.style.transform = `translateY(${((1 - p) * 100).toFixed(2)}%)`;
        }
        const hot = peak > HOT_DB;
        if (hot !== drawnHot) {
          drawnHot = hot;
          peakEl.classList.toggle('hot', hot);
        }
      }
    }
  }

  const peaked: Peaked = {
    tick(now: number): boolean {
      const hold = tokenMs('--t-peak-hold');
      if (now - peakAt > hold) {
        const dt = lastTick > 0 ? (now - lastTick) / 1000 : 0;
        const next = Math.max(level, peak - FALL_DB_S * dt);
        if (next !== peak) {
          peak = next;
          draw();
        }
      }
      lastTick = now;
      return peak > level;
    },
  };

  /** Shows a level in dBFS (anything at or below -60 is empty). Cheap; call at any rate. */
  export function set(db: number): void {
    const next = Number.isFinite(db) ? Math.min(METER_MAX_DB, Math.max(METER_MIN_DB, db)) : METER_MIN_DB;
    if (next === level && next === peak) return;
    level = next;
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
  <div class="peak-wrap" bind:this={peakWrap}>
    <div class="peak" bind:this={peakEl}></div>
  </div>
</div>

<style>
  .meter {
    --bar: var(--fg-1);
    position: relative;
    overflow: hidden;
    contain: layout paint style;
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

  /* -60..-1 dB in the bar color, -1..0 dB in --err (1/60 of the length). */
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

  .peak-wrap {
    position: absolute;
    inset: 0;
    visibility: hidden;
    pointer-events: none;
    will-change: transform;
  }

  .peak {
    position: absolute;
    border-radius: var(--r-pill);
    background: var(--bar);
  }

  .horizontal .peak {
    top: 0;
    bottom: 0;
    right: 0;
    width: var(--peak-tick);
  }

  .vertical .peak {
    left: 0;
    right: 0;
    top: 0;
    height: var(--peak-tick);
  }

  .peak:global(.hot) {
    background: var(--err);
  }
</style>
