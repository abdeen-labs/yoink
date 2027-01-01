<!-- SPDX-License-Identifier: MPL-2.0
     Copyright Abdeen Industries -->
<!-- The transport (ui-spec 6.1), 48 px, padding 0 16: the time at the left; in the center a
     capsule with to-in, frame-back, play/pause, frame-forward, to-out and, 8 px on, loop and crop;
     at the right "Mix", the stereo master meter and the limiter dot. The time and meters are written to
     the DOM by the frame callback. -->
<script lang="ts">
  import { formatDurationPrecise, formatTimecode } from '../../lib/format';
  import { editor } from '../../lib/stores/editor.svelte';
  import Meter from '../../lib/ui/Meter.svelte';
  import TransportButton from './TransportButton.svelte';

  interface Props {
    disabled: boolean;
    toIn: () => void;
    toOut: () => void;
    step: (frames: number) => void;
    toggle: () => void;
  }

  let { disabled, toIn, toOut, step, toggle }: Props = $props();

  let timeEl: HTMLSpanElement | undefined;
  let left: Meter | undefined = $state();
  let right: Meter | undefined = $state();
  let dot: HTMLSpanElement | undefined;
  let shown = '';

  /** Writes the current time (only when the shown text changes). */
  export function setTime(t: number): void {
    const text = formatTimecode(t);
    if (text === shown || !timeEl) return;
    shown = text;
    timeEl.textContent = text;
  }

  export function setLevels(l: number, r: number): void {
    left?.set(l);
    right?.set(r);
  }

  export function resetLevels(): void {
    left?.reset();
    right?.reset();
  }

  export function setLimiter(active: boolean): void {
    dot?.classList.toggle('active', active);
  }
</script>

<div class="transport">
  <div class="time num">
    <span class="sr-only">Playback time, clip length {formatDurationPrecise(editor.duration)}</span>
    <span class="now" aria-hidden="true" bind:this={timeEl}>00:00.00</span>
    <span class="total" aria-hidden="true">/ {formatTimecode(editor.duration)}</span>
  </div>

  <div class="capsule">
    <TransportButton icon="to-in" label="Go to in point" shortcut="Home" {disabled} onclick={toIn} />
    <TransportButton icon="frame-back" label="Previous frame" shortcut="←" {disabled} onclick={() => step(-1)} />
    <TransportButton
      play
      icon={editor.playing ? 'pause' : 'play'}
      label={editor.playing ? 'Pause' : 'Play'}
      shortcut="Space"
      {disabled}
      onclick={toggle}
    />
    <TransportButton icon="frame-forward" label="Next frame" shortcut="→" {disabled} onclick={() => step(1)} />
    <TransportButton icon="to-out" label="Go to out point" shortcut="End" {disabled} onclick={toOut} />
    <span class="gap"></span>
    <TransportButton icon="loop" label="Loop selection" pressed={editor.loop} onclick={() => (editor.loop = !editor.loop)} />
    <TransportButton
      icon="crop"
      label="Crop"
      shortcut="C"
      pressed={editor.cropping}
      disabled={disabled || editor.exportLocked}
      onclick={() => editor.toggleCropping()}
    />
  </div>

  <div class="mix">
    <span class="small mix-label">Mix</span>
    <div class="meters">
      <Meter bind:this={left} label="Mix level, left" />
      <Meter bind:this={right} label="Mix level, right" />
    </div>
    <span class="dot" bind:this={dot} role="img" aria-label="Limiter"></span>
  </div>
</div>

<style>
  .transport {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    column-gap: var(--s-8);
    align-items: center;
    container: transport / inline-size;
    height: var(--ed-transport-h);
    padding: 0 var(--s-16);
    flex: none;
  }

  .time {
    white-space: nowrap;
  }

  .now {
    color: var(--fg-0);
    font-weight: var(--fw-bold);
  }

  .total {
    color: var(--fg-2);
  }

  /* --bg-2, pill, padding 4. */
  .capsule {
    display: flex;
    align-items: center;
    padding: var(--ed-capsule-pad);
    border-radius: var(--r-pill);
    background: var(--bg-2);
  }

  .gap {
    width: var(--ed-loop-gap);
    flex: none;
  }

  .mix {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: var(--s-8);
  }

  .mix-label {
    color: var(--fg-1);
  }

  /* The narrowest window with the export panel open has no room for it. */
  @container transport (max-width: 560px) {
    .mix-label {
      display: none;
    }
  }

  /* Two 96 x 4 pills, 3 px apart, in --fg-1 (the Meter's neutral tone) over --bg-4. */
  .meters {
    --meter-thickness: var(--ed-mix-h);
    display: flex;
    flex-direction: column;
    gap: var(--ed-mix-gap);
    width: var(--ed-mix-w);
  }

  .dot {
    width: var(--ed-limiter-dot);
    height: var(--ed-limiter-dot);
    border-radius: var(--r-pill);
    background: var(--fg-3);
    flex: none;
  }

  .dot:global(.active) {
    background: var(--warn);
  }
</style>
