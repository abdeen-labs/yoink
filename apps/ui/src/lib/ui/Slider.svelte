<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts" module>
  /** Maps values to the fraction of travel (0..1) and back, for non-linear sliders. */
  export interface SliderScale {
    toPosition: (value: number) => number;
    fromPosition: (fraction: number) => number;
  }

  /**
   * A piecewise-linear scale through `(fraction, value)` points, sorted by fraction, covering
   * 0 and 1. The editor's gain taper is
   * `piecewiseScale([[0, -60], [0.25, -30], [0.5, -12], [0.75, 0], [1, 12]])`.
   */
  export function piecewiseScale(points: readonly (readonly [number, number])[]): SliderScale {
    const lerp = (x: number, xs: number[], ys: number[]) => {
      if (x <= (xs[0] ?? 0)) return ys[0] ?? 0;
      for (let i = 1; i < xs.length; i++) {
        const x0 = xs[i - 1] ?? 0;
        const x1 = xs[i] ?? 0;
        if (x <= x1) {
          const y0 = ys[i - 1] ?? 0;
          const y1 = ys[i] ?? 0;
          return x1 === x0 ? y1 : y0 + ((x - x0) / (x1 - x0)) * (y1 - y0);
        }
      }
      return ys[ys.length - 1] ?? 0;
    };
    const fs = points.map((p) => p[0]);
    const vs = points.map((p) => p[1]);
    return {
      toPosition: (v) => lerp(v, vs, fs),
      fromPosition: (f) => lerp(f, fs, vs),
    };
  }
</script>

<script lang="ts">
  interface Props {
    value: number;
    min: number;
    max: number;
    /** Arrow-key step; also the rounding of dragged values. */
    step?: number;
    /** Shift+arrow (and Shift+wheel) step. */
    fineStep?: number;
    /** PageUp/PageDown step. */
    pageStep?: number;
    /** Wheel step per notch; no wheel handling when absent. */
    wheelStep?: number | undefined;
    /** Value of the Home key (default `min`). */
    homeValue?: number | undefined;
    /** Value restored by a double-click; none when absent. */
    resetValue?: number | undefined;
    /** Values with a tick mark under the track. */
    ticks?: readonly number[];
    /** Values the thumb snaps to while dragging (Alt disables). */
    snaps?: readonly number[];
    /** Snap distance in pixels. */
    snapPx?: number;
    /** Non-linear mapping between value and position. */
    scale?: SliderScale | undefined;
    /** Accessible name (use `aria-labelledby` instead when a visible label exists). */
    label?: string | undefined;
    'aria-labelledby'?: string | undefined;
    /** Spoken value, such as `+3.5 decibels`. */
    valueText?: ((value: number) => string) | undefined;
    disabled?: boolean;
    /** The lane gain form: a 6 px track and a 14 px thumb in a 22 px band. */
    compact?: boolean;
    /** Color of the filled part, a color token such as `var(--track-game)` (default the
     *  accent). */
    fill?: string | undefined;
    /** Every change, while dragging too. */
    oninput?: (value: number) => void;
    /** A finished change (pointer up, key, wheel, reset). */
    onchange?: (value: number) => void;
    /** Gallery only: forced visual state. */
    'data-state'?: string | undefined;
  }

  let {
    value = $bindable(),
    min,
    max,
    step = 1,
    fineStep,
    pageStep,
    wheelStep,
    homeValue,
    resetValue,
    ticks = [],
    snaps = [],
    snapPx = 3,
    scale,
    label,
    'aria-labelledby': labelledBy,
    valueText,
    disabled = false,
    compact = false,
    fill,
    oninput,
    onchange,
    'data-state': dataState,
  }: Props = $props();

  let track: HTMLDivElement | undefined = $state();
  let dragging = false;

  const linear: SliderScale = {
    toPosition: (v) => (max === min ? 0 : (v - min) / (max - min)),
    fromPosition: (f) => min + f * (max - min),
  };
  const map = $derived(scale ?? linear);
  const clamp01 = (f: number) => Math.min(1, Math.max(0, f));
  const fraction = $derived(clamp01(map.toPosition(value)));

  function roundTo(v: number, s: number): number {
    if (!(s > 0)) return v;
    const r = Math.round(v / s) * s;
    const decimals = Math.max(0, -Math.floor(Math.log10(s)));
    return Number(r.toFixed(Math.min(decimals + 1, 10)));
  }

  function clampValue(v: number): number {
    return Math.min(max, Math.max(min, v));
  }

  function update(v: number, final: boolean) {
    const next = clampValue(v);
    if (next !== value) {
      value = next;
      oninput?.(next);
    }
    if (final) onchange?.(value);
  }

  let dragRect: { left: number; width: number } | null = null;

  function valueAt(clientX: number, alt: boolean, rect?: { left: number; width: number }): number {
    const r = rect ?? track?.getBoundingClientRect();
    if (!r || r.width <= 0) return value;
    const f = clamp01((clientX - r.left) / r.width);
    if (!alt) {
      for (const s of snaps) {
        const px = clamp01(map.toPosition(s)) * r.width;
        if (Math.abs(px - f * r.width) <= snapPx) return s;
      }
    }
    return roundTo(map.fromPosition(f), fineStep ?? step);
  }

  function onpointerdown(e: PointerEvent) {
    if (disabled || e.button !== 0) return;
    const target = e.currentTarget as HTMLElement;
    target.setPointerCapture(e.pointerId);
    target.focus();
    dragging = true;
    const r = track?.getBoundingClientRect();
    dragRect = r ? { left: r.left, width: r.width } : null;
    update(valueAt(e.clientX, e.altKey, dragRect ?? undefined), false);
    e.preventDefault();
  }

  function onpointermove(e: PointerEvent) {
    if (!dragging) return;
    update(valueAt(e.clientX, e.altKey, dragRect ?? undefined), false);
  }

  function onpointerup(e: PointerEvent) {
    if (!dragging) return;
    dragging = false;
    dragRect = null;
    (e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId);
    onchange?.(value);
  }

  function onkeydown(e: KeyboardEvent) {
    if (disabled) return;
    const s = e.shiftKey ? (fineStep ?? step) : step;
    const page = pageStep ?? step * 10;
    let next: number;
    switch (e.key) {
      case 'ArrowRight':
      case 'ArrowUp':
        next = roundTo(value + s, s);
        break;
      case 'ArrowLeft':
      case 'ArrowDown':
        next = roundTo(value - s, s);
        break;
      case 'PageUp':
        next = value + page;
        break;
      case 'PageDown':
        next = value - page;
        break;
      case 'Home':
        next = homeValue ?? min;
        break;
      case 'End':
        next = max;
        break;
      default:
        return;
    }
    e.preventDefault();
    update(next, true);
  }

  function onwheel(e: WheelEvent) {
    // With Shift held, Chromium reports a vertical wheel as horizontal (deltaX).
    const delta = e.deltaY !== 0 ? e.deltaY : e.shiftKey ? e.deltaX : 0;
    if (disabled || wheelStep === undefined || delta === 0) return;
    e.preventDefault();
    const s = e.shiftKey ? (fineStep ?? wheelStep / 10) : wheelStep;
    update(roundTo(value + (delta < 0 ? s : -s), s), true);
  }

  function ondblclick() {
    if (disabled || resetValue === undefined) return;
    update(resetValue, true);
  }
</script>

<div
  class="slider"
  class:disabled
  class:compact
  style:--fill={fill}
  role="slider"
  tabindex={disabled ? -1 : 0}
  aria-label={label}
  aria-labelledby={labelledBy}
  aria-valuemin={min}
  aria-valuemax={max}
  aria-valuenow={Number.isFinite(value) ? value : min}
  aria-valuetext={valueText?.(value)}
  aria-disabled={disabled || undefined}
  data-state={dataState}
  {onpointerdown}
  {onpointermove}
  {onpointerup}
  onpointercancel={onpointerup}
  {onkeydown}
  {onwheel}
  {ondblclick}
>
  <div class="track" bind:this={track}>
    <div class="fill" style:width="{fraction * 100}%"></div>
    <div class="thumb" style:left="{fraction * 100}%"></div>
  </div>
  {#if ticks.length > 0}
    <div class="ticks" aria-hidden="true">
      {#each ticks as t (t)}
        <span class="tick" style:left="{clamp01(map.toPosition(t)) * 100}%"></span>
      {/each}
    </div>
  {/if}
</div>

<style>
  /* The track is centered on the thumb, which fills the band's height; ticks sit below the
     track. The track is inset by half a thumb on each side so the thumb never overflows. */
  .slider {
    --thumb: var(--slider-thumb);
    --track: var(--slider-track);
    --band: var(--slider-h);
    position: relative;
    width: 100%;
    min-width: var(--s-48);
    height: var(--band);
    touch-action: none;
    border-radius: var(--r-pill);
  }

  .compact {
    --thumb: var(--slider-thumb-compact);
    --track: var(--slider-track-compact);
    --band: var(--slider-h-compact);
  }

  .track {
    position: absolute;
    left: calc(var(--thumb) / 2);
    right: calc(var(--thumb) / 2);
    top: calc((var(--band) - var(--track)) / 2);
    height: var(--track);
    border-radius: var(--r-pill);
    background: var(--bg-4);
  }

  .fill {
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    border-radius: var(--r-pill);
    background: var(--fill, var(--accent));
  }

  .thumb {
    position: absolute;
    top: calc((var(--track) - var(--thumb)) / 2);
    width: var(--thumb);
    height: var(--thumb);
    margin-left: calc(var(--thumb) / -2);
    border-radius: var(--r-pill);
    background: var(--fg-0);
    box-shadow: var(--shadow-knob);
    transition: transform var(--t-fast) var(--ease-spring);
  }

  .slider:hover:not(.disabled) .thumb,
  .slider[data-state~='hover']:not(.disabled) .thumb {
    transform: scale(var(--thumb-hover-scale));
  }

  .ticks {
    position: absolute;
    left: calc(var(--thumb) / 2);
    right: calc(var(--thumb) / 2);
    top: calc((var(--band) + var(--track)) / 2 + var(--tick-w));
    height: var(--tick-h);
  }

  .tick {
    position: absolute;
    top: 0;
    width: var(--tick-w);
    height: var(--tick-h);
    margin-left: calc(var(--tick-w) / -2);
    border-radius: var(--r-pill);
    background: var(--line-2);
  }

  .disabled .fill {
    background: var(--fg-3);
  }

  .disabled .thumb {
    background: var(--fg-3);
    box-shadow: none;
  }
</style>
