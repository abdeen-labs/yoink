<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!-- An audio lane's header (ui-spec 6.2), padding 6 12: row 1 the track's badge, its name, M and
     S; row 2 the compact gain slider filled in the track color and the dB field; at the right
     edge the lane's vertical meter; the focused lane's bar at the left edge. -->
<script lang="ts">
  import type { EditorTrack } from '../../lib/api';
  import { dbValueText, formatDb } from '../../lib/format';
  import { editor, GAIN_MAX_DB, GAIN_MIN_DB, type LaneEdit } from '../../lib/stores/editor.svelte';
  import Badge from '../../lib/ui/Badge.svelte';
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
  const fill = $derived(track.role === 'other' ? 'var(--fg-1)' : `var(--track-${track.role})`);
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
  class={['header', { focused }]}
  onpointerdown={() => (editor.focusLane = lane)}
  onfocusin={() => (editor.focusLane = lane)}
>
  <div class="row">
    <Badge track={track.role === 'other' ? lane + 1 : track.role} />
    <span class="name label" id={nameId}>{track.name}</span>
    <button
      type="button"
      class="toggle mute micro"
      aria-pressed={edit.muted}
      disabled={locked}
      aria-label="Mute {track.name}"
      {@attach tooltip(() => ({ text: 'Mute', shortcut: 'M' }))}
      onclick={() => editor.toggleMute(lane)}>M</button
    >
    <button
      type="button"
      class="toggle solo micro"
      aria-pressed={edit.solo}
      disabled={locked}
      aria-label="Solo {track.name}"
      {@attach tooltip(() => ({ text: 'Solo', shortcut: 'S' }))}
      onclick={() => editor.toggleSolo(lane)}>S</button
    >
  </div>
  <div class="row gain">
    <div class="slider">
      <Slider
        compact
        {fill}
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
  /* Padding 6 12; the rows stop 4 px before the meter, which is 6 px from the right edge. */
  .header {
    position: relative;
    display: flex;
    flex-direction: column;
    height: 100%;
    padding: var(--ed-head-pad-y) calc(var(--ed-meter-right) + var(--ed-meter-w) + var(--ed-meter-gap))
      var(--ed-head-pad-y) var(--ed-head-pad-x);
  }

  /* The focused lane: a 3 px --fg-0 bar with round ends at the left edge. */
  .focused::before {
    content: '';
    position: absolute;
    left: 0;
    top: var(--ed-meter-inset);
    bottom: var(--ed-meter-inset);
    width: var(--ed-focus-bar);
    border-radius: var(--r-pill);
    background: var(--fg-0);
  }

  .row {
    display: flex;
    align-items: center;
    gap: var(--s-8);
    height: var(--ed-row-h);
    flex: none;
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* M and S: 22 x 22, radius 7, --bg-2, --fg-1; 4 px apart. */
  .toggle {
    --rond: var(--rond-round);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: var(--ed-ms);
    height: var(--ed-ms);
    padding: 0;
    border: 0;
    border-radius: var(--ed-ms-r);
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

  .solo {
    margin-left: calc(var(--s-4) - var(--s-8));
  }

  .mute[aria-pressed='true'] {
    background: var(--warn-soft);
    color: var(--warn);
  }

  .solo[aria-pressed='true'] {
    background: var(--accent-soft);
    color: var(--accent);
  }

  /* Locked while an export runs: --fg-3 text, like a disabled button. */
  .toggle:disabled {
    color: var(--fg-3);
  }

  .slider {
    display: flex;
    width: var(--ed-gain-w);
    flex: none;
  }

  .db {
    display: flex;
    width: var(--ed-db-w);
    flex: none;
  }

  /* A 6 px pill, the lane's height less 8, at the header's right edge. */
  .meter {
    --meter-thickness: var(--ed-meter-w);
    position: absolute;
    top: var(--ed-meter-inset);
    right: var(--ed-meter-right);
    bottom: var(--ed-meter-inset);
    display: flex;
  }
</style>
