<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- An audio lane's header (ui-spec 6.2): marker, name, mute and solo, gain slider, dB field and
     the lane's level meter. -->
<script lang="ts">
  import type { EditorTrack } from '../../lib/api';
  import { dbValueText, formatDb } from '../../lib/format';
  import { editor, GAIN_MAX_DB, GAIN_MIN_DB, type LaneEdit } from '../../lib/stores/editor.svelte';
  import Meter from '../../lib/ui/Meter.svelte';
  import NumberField from '../../lib/ui/NumberField.svelte';
  import Slider, { piecewiseScale } from '../../lib/ui/Slider.svelte';
  import { tooltip } from '../../lib/ui/tooltip-action.svelte';

  interface Props {
    lane: number;
    track: EditorTrack;
    edit: LaneEdit;
    focused: boolean;
  }

  let { lane, track, edit, focused }: Props = $props();

  const TAPER = piecewiseScale([
    [0, -60],
    [0.25, -30],
    [0.5, -12],
    [0.75, 0],
    [1, 12],
  ]);
  const tone = $derived(track.role === 'other' ? 'neutral' : track.role);
  const nameId = $derived(`lane-name-${lane}`);

  let meter: Meter | undefined = $state();

  /** The lane's level in dBFS; called from the frame callback. */
  export function setLevel(db: number): void {
    meter?.set(db);
  }

  export function resetLevel(): void {
    meter?.reset();
  }

  function parseDb(text: string): number | null {
    const t = text.replace(/db/i, '').replace('−', '-').replace(',', '.').trim();
    if (/^-?(∞|inf(inity)?)$/i.test(t)) return GAIN_MIN_DB;
    const v = parseFloat(t);
    return Number.isNaN(v) ? null : v;
  }

  const sliderValueText = (v: number) => dbValueText(v, GAIN_MIN_DB);
  /** An export runs: gains, mute and solo are locked. */
  const locked = $derived(editor.exportLocked);
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions: the
     lane is also focused by the keys 1-3 and by focusing any of its controls. -->
<div
  class="header"
  class:focused
  onpointerdown={() => (editor.focusLane = lane)}
  onfocusin={() => (editor.focusLane = lane)}
>
  <div class="row">
    <span class="marker {tone}" aria-hidden="true"></span>
    <span class="name label" id={nameId}>{track.name}</span>
    <button
      type="button"
      class="toggle mute num-s"
      aria-pressed={edit.muted}
      disabled={locked}
      aria-label="Mute {track.name}"
      use:tooltip={{ text: 'Mute', shortcut: 'M' }}
      onclick={() => editor.toggleMute(lane)}>M</button
    >
    <button
      type="button"
      class="toggle solo num-s"
      aria-pressed={edit.solo}
      disabled={locked}
      aria-label="Solo {track.name}"
      use:tooltip={{ text: 'Solo', shortcut: 'S' }}
      onclick={() => editor.toggleSolo(lane)}>S</button
    >
  </div>
  <div class="row gain">
    <div class="slider">
      <Slider
        value={edit.gain_db}
        min={GAIN_MIN_DB}
        max={GAIN_MAX_DB}
        step={1}
        fineStep={0.1}
        pageStep={6}
        wheelStep={1}
        homeValue={0}
        resetValue={0}
        ticks={[0]}
        snaps={[0]}
        snapPx={3}
        scale={TAPER}
        label="{track.name} gain"
        disabled={locked}
        valueText={sliderValueText}
        oninput={(v) => {
          editor.begin();
          editor.setGain(lane, v);
        }}
        onchange={() => editor.end()}
      />
    </div>
    <div class="db">
      <NumberField
        compact
        value={edit.gain_db}
        min={GAIN_MIN_DB}
        max={GAIN_MAX_DB}
        step={1}
        fineStep={0.1}
        decimals={1}
        label="{track.name} gain in decibels"
        disabled={locked}
        format={(v) => formatDb(v, GAIN_MIN_DB)}
        parse={parseDb}
        valueText={sliderValueText}
        onchange={(v) => editor.setGain(lane, v)}
      />
    </div>
  </div>
  <div class="meter">
    <Meter bind:this={meter} orientation="vertical" {tone} label="{track.name} level" />
  </div>
</div>

<style>
  .header {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: var(--s-8);
    height: 100%;
    padding: var(--s-8) var(--s-12);
  }

  /* The focused lane: a 2 px bar at the left edge. */
  .focused::before {
    content: '';
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: var(--lane-focus-bar);
    background: var(--fg-0);
  }

  .row {
    display: flex;
    align-items: center;
    gap: var(--s-8);
    height: var(--lane-row-h);
    flex: none;
  }

  .marker {
    width: var(--track-marker-w);
    height: var(--track-marker-h);
    flex: none;
    background: var(--fg-1);
  }

  .marker.game {
    background: var(--track-game);
  }

  .marker.comms {
    background: var(--track-comms);
  }

  .marker.mic {
    background: var(--track-mic);
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .toggle {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: var(--lane-toggle);
    height: var(--lane-toggle);
    padding: 0;
    border: 0;
    border-radius: var(--r-1);
    background: var(--bg-2);
    color: var(--fg-1);
    flex: none;
    transition:
      background-color var(--t-fast) var(--ease),
      color var(--t-fast) var(--ease);
  }

  .toggle:hover:enabled {
    background: var(--bg-3);
    color: var(--fg-0);
  }

  /* Locked while an export runs: --fg-3 text, like a disabled button. */
  .toggle:disabled {
    color: var(--fg-3);
  }

  /* M and S sit 4 px apart. */
  .solo {
    margin-left: calc(var(--s-4) - var(--s-8));
  }

  .mute[aria-pressed='true'] {
    background: var(--bg-4);
    color: var(--warn);
  }

  .solo[aria-pressed='true'] {
    background: var(--bg-4);
    color: var(--fg-0);
  }

  .gain {
    gap: var(--s-8);
  }

  .slider {
    display: flex;
    width: var(--lane-slider-w);
    flex: none;
  }

  .db {
    width: var(--lane-db-w);
    flex: none;
  }

  .meter {
    position: absolute;
    top: 0;
    right: 0;
    bottom: 0;
    display: flex;
  }
</style>
