<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The transport row (ui-spec 6.1): time readout, transport buttons, loop, the master meter and
     the limiter dot. The time and meters are written to the DOM by the frame callback. -->
<script lang="ts">
  import { formatDurationPrecise, formatTimecode } from '../../lib/format';
  import { editor } from '../../lib/stores/editor.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import Icon from '../../lib/ui/Icon.svelte';
  import Meter from '../../lib/ui/Meter.svelte';
  import { tooltip } from '../../lib/ui/tooltip-action.svelte';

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

  <div class="buttons">
    <Button variant="ghost" icon="to-in" label="Go to in point" shortcut="Home" {disabled} onclick={toIn} />
    <Button variant="ghost" icon="frame-back" label="Previous frame" shortcut="←" {disabled} onclick={() => step(-1)} />
    <button
      type="button"
      class="play"
      aria-label={editor.playing ? 'Pause' : 'Play'}
      use:tooltip={{ text: editor.playing ? 'Pause' : 'Play', shortcut: 'Space' }}
      {disabled}
      onclick={toggle}
    >
      <Icon name={editor.playing ? 'pause' : 'play'} />
    </button>
    <Button variant="ghost" icon="frame-forward" label="Next frame" shortcut="→" {disabled} onclick={() => step(1)} />
    <Button variant="ghost" icon="to-out" label="Go to out point" shortcut="End" {disabled} onclick={toOut} />
    <span class="gap"></span>
    <Button
      variant="ghost"
      icon="loop"
      label="Loop selection"
      pressed={editor.loop}
      onclick={() => (editor.loop = !editor.loop)}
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
    align-items: center;
    height: var(--transport-h);
    padding: 0 var(--s-16);
    border-bottom: var(--hairline) solid var(--line-1);
    flex: none;
  }

  .time {
    white-space: nowrap;
  }

  .now {
    color: var(--fg-0);
  }

  .total {
    color: var(--fg-2);
  }

  .buttons {
    display: flex;
    align-items: center;
    gap: var(--s-4);
  }

  /* 16 px between to-out and loop: this spacer plus the row's two 4 px gaps around it. */
  .gap {
    width: calc(var(--s-16) - var(--s-4) * 2);
    flex: none;
  }

  /* 32 x 32 on --bg-2: the only filled icon. */
  .play {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: var(--play-button);
    height: var(--play-button);
    padding: 0;
    border: 0;
    border-radius: var(--r-1);
    background: var(--bg-2);
    color: var(--fg-0);
    transition: background-color var(--t-fast) var(--ease);
  }

  .play:hover:not(:disabled) {
    background: var(--bg-3);
  }

  .play:disabled {
    color: var(--fg-3);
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

  /* Two 96 x 3 bars, 2 px apart, in --fg-1 (the Meter's neutral tone). */
  .meters {
    --meter-thickness: var(--mix-meter-h);
    display: flex;
    flex-direction: column;
    gap: var(--mix-meter-gap);
    width: var(--mix-meter-w);
  }

  .dot {
    width: var(--limiter-dot);
    height: var(--limiter-dot);
    border-radius: 50%;
    background: var(--fg-3);
    flex: none;
  }

  .dot:global(.active) {
    background: var(--warn);
  }
</style>
