<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!-- Settings, Video (ui-spec 8, 8.1). Every row here restarts the buffer. -->
<script lang="ts">
  import { onDestroy, onMount, untrack } from 'svelte';
  import { backend } from '../../lib/api';
  import type {
    BufferEstimate,
    DisplayInfo,
    EncoderInfo,
    EncoderPreset,
    RateControl,
    Resolution,
    Settings,
  } from '../../lib/api/types';
  import { LatestRequest } from '../../lib/latest-request';
  import {
    approxMb,
    bitrateAt,
    bitratePosition,
    BITRATE_STOPS,
    captureDisplay,
    currentQuality,
    encoderOptions,
    outputHeight,
    qualityTiles,
    type QualityTile,
    RESOLUTIONS,
    suggestedBitrateMbps,
    suggestionNote,
  } from '../../lib/settings-format';
  import { recorder } from '../../lib/stores/recorder.svelte';
  import { settingsStore } from '../../lib/stores/settings.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import NumberField from '../../lib/ui/NumberField.svelte';
  import Segmented from '../../lib/ui/Segmented.svelte';
  import Select from '../../lib/ui/Select.svelte';
  import Slider from '../../lib/ui/Slider.svelte';
  import Toggle from '../../lib/ui/Toggle.svelte';
  import Group from './Group.svelte';
  import QualityTiles from './QualityTiles.svelte';
  import Row from './Row.svelte';

  interface Props {
    displays: DisplayInfo[];
  }

  let { displays }: Props = $props();

  const s = $derived(settingsStore.view);
  const off = $derived(!settingsStore.ready);

  // The recorder's own buffer figures for the settings as edited.
  // One request at a time; edits made meanwhile send their latest state when it returns.
  let estimate: BufferEstimate | null = $state(null);
  const estimates = new LatestRequest<Settings, BufferEstimate>(
    (x) => backend.settingsEstimate(x),
    (e) => (estimate = e),
  );
  // Only request a new buffer estimate when fields that affect the estimate actually change,
  // avoiding redundant deep clones and IPC round-trips on unrelated edits (e.g. mic gain drags).
  const estimateKey = $derived(
    `${s.replay.seconds}|${s.video.resolution}|${s.video.fps}|${s.video.rate_control}|${s.video.bitrate_kbps}|${s.video.encoder}|${s.capture.display}|${s.audio.game.enabled}|${s.audio.comms.enabled}|${s.audio.mic.enabled}`,
  );
  $effect(() => {
    void estimateKey;
    estimates.request(untrack(() => $state.snapshot(s) as Settings));
  });
  onDestroy(() => estimates.close());

  const display = $derived(captureDisplay(displays, s.capture.display));
  const displayHeight = $derived(display?.height ?? null);
  const resolutionOptions = $derived(
    RESOLUTIONS.map((r) => ({
      value: r.value,
      label: r.label,
      disabled: r.height !== null && displayHeight !== null && r.height > displayHeight,
    })),
  );

  const fpsOptions = [30, 60, 120].map((f) => ({ value: f, label: String(f) }));
  const rateOptions: { value: RateControl; label: string }[] = [
    { value: 'vbr', label: 'VBR' },
    { value: 'cbr', label: 'CBR' },
  ];
  const presetOptions: { value: EncoderPreset; label: string }[] = [
    { value: 'performance', label: 'Performance' },
    { value: 'balanced', label: 'Balanced' },
    { value: 'quality', label: 'Quality' },
  ];

  const height = $derived(outputHeight(s.video.resolution, displayHeight) ?? 1080);
  const suggested = $derived(suggestedBitrateMbps(height, s.video.fps));
  const mbps = $derived(Math.round(s.video.bitrate_kbps / 1000));

  let encoders: EncoderInfo[] = $state([]);
  const encoderList = $derived(encoderOptions(encoders, recorder.status?.video?.encoder ?? null, s.video.encoder));

  // The Quality tiles stand for three settings; each can still be changed on its own.
  const QUALITY_PATHS = ['video.resolution', 'video.fps', 'video.bitrate_kbps'] as const;
  const tiles = $derived(qualityTiles(displayHeight));
  const quality = $derived(currentQuality(s.video, displayHeight));

  function setQuality(q: QualityTile) {
    settingsStore.change((x) => {
      x.video.resolution = q.resolution;
      x.video.fps = q.fps;
      x.video.bitrate_kbps = q.bitrate_kbps;
    }, QUALITY_PATHS);
  }

  function setBitrate(kbps: number) {
    settingsStore.change((x) => (x.video.bitrate_kbps = kbps));
  }

  onMount(() => {
    backend.request('encoders.list').then(
      (list) => (encoders = list),
      () => {},
    );
  });
</script>

<Group>
  <Row
    label="Quality"
    help="Better quality makes larger files."
    wide
    paths={QUALITY_PATHS}
    keywords={['resolution', 'fps', 'preset', ...tiles.flatMap((t) => [t.name, t.text])]}
  >
    {#snippet children()}
      <QualityTiles {tiles} value={quality} label="Quality" disabled={off} onchange={setQuality} />
    {/snippet}
    {#snippet below()}
      <!-- Always one line, so nothing below moves when a tile is chosen. -->
      <span class="small limit">
        {quality === null ? 'You have a mix of your own, set under Fine-tuning.' : 'This sets the resolution, the frame rate and the bitrate for you.'}
      </span>
    {/snippet}
  </Row>

  <Row label="Replay memory" help="What the replay takes of your PC's memory while it records." keywords={['RAM', 'MB', 'estimate']}>
    {#snippet children()}
      <span class="estimate">
        <span class="num">{estimate ? `${approxMb(estimate.typical_bytes)} for ${s.replay.seconds} s` : '–'}</span>
        {#if estimate}<span class="small limit">at most {Math.round(estimate.limit_bytes / 1e6)} MB</span>{/if}
      </span>
    {/snippet}
  </Row>

  <Row label="HDR" help="Keeps the colors right when your screen is in HDR." paths={['video.hdr_tonemap']} keywords={['Tone-map HDR to SDR', 'tone mapping']}>
    {#snippet children(id)}
      <Toggle
        checked={s.video.hdr_tonemap}
        aria-labelledby={id}
        disabled={off}
        onchange={(on) => settingsStore.change((x) => (x.video.hdr_tonemap = on))}
      />
    {/snippet}
  </Row>
</Group>

<Group title="Fine-tuning" note="The defaults are good. Change these only if you want to.">
  <Row label="Resolution" help="How sharp the picture is. Never larger than your screen." paths={['video.resolution']} keywords={['size', ...RESOLUTIONS.map((r) => r.label)]}>
    {#snippet children(id)}
      <Select
        options={resolutionOptions}
        value={s.video.resolution}
        aria-labelledby={id}
        disabled={off}
        onchange={(v: Resolution) => settingsStore.change((x) => (x.video.resolution = v))}
      />
    {/snippet}
  </Row>

  <Row label="Frame rate" help="How smooth movement looks." paths={['video.fps']} keywords={['fps', ...fpsOptions.map((o) => o.label)]}>
    {#snippet children()}
      <Segmented
        options={fpsOptions}
        value={s.video.fps}
        label="Frame rate"
        disabled={off}
        onchange={(v) => settingsStore.change((x) => (x.video.fps = v))}
      />
    {/snippet}
  </Row>

  <Row label="Bitrate" help="How much detail is kept." paths={['video.bitrate_kbps']} keywords={['Mbps', 'quality', 'Use suggested']}>
    {#snippet children(id)}
      <span class="slider">
        <Slider
          value={bitratePosition(s.video.bitrate_kbps)}
          min={0}
          max={BITRATE_STOPS.length - 1}
          step={1}
          aria-labelledby={id}
          valueText={(p) => `${bitrateAt(p) / 1000} megabits per second`}
          disabled={off}
          oninput={(p) => setBitrate(bitrateAt(p))}
        />
      </span>
      <span class="number">
        <NumberField
          value={mbps}
          min={2}
          max={150}
          unit="Mbps"
          label="Bitrate in megabits per second"
          disabled={off}
          onchange={(v) => setBitrate(v * 1000)}
        />
      </span>
    {/snippet}
    {#snippet below()}
      <!-- The line is always there (one row height while the slider moves): the button, or the
           note naming the height and frame rate the suggestion is for. -->
      <span class="suggestion">
        {#if mbps !== suggested}
          <Button variant="ghost" disabled={off} onclick={() => setBitrate(suggested * 1000)}>
            Use suggested ({suggested} Mbps)
          </Button>
        {:else}
          <span class="small limit">{suggestionNote(height, s.video.fps)}</span>
        {/if}
      </span>
    {/snippet}
  </Row>

  <Row label="Rate control" help="VBR saves space in calm scenes. CBR is always the same size." paths={['video.rate_control']} keywords={rateOptions.map((o) => o.label)}>
    {#snippet children()}
      <Segmented
        options={rateOptions}
        value={s.video.rate_control}
        label="Rate control"
        disabled={off}
        onchange={(v) => settingsStore.change((x) => (x.video.rate_control = v))}
      />
    {/snippet}
  </Row>

  <Row label="Encoder" help="The part of your graphics card that makes the video." paths={['video.encoder']} keywords={['GPU', 'NVIDIA', 'AMD', 'Intel', 'H.264', ...encoderList.map((o) => o.label)]}>
    {#snippet children(id)}
      <Select
        options={encoderList}
        value={s.video.encoder}
        aria-labelledby={id}
        disabled={off}
        onchange={(v) => settingsStore.change((x) => (x.video.encoder = v))}
      />
    {/snippet}
  </Row>

  <Row label="Encoder preset" help="Performance is lighter on your graphics card." paths={['video.preset']} keywords={presetOptions.map((o) => o.label)}>
    {#snippet children()}
      <Segmented
        options={presetOptions}
        value={s.video.preset}
        label="Encoder preset"
        disabled={off}
        onchange={(v) => settingsStore.change((x) => (x.video.preset = v))}
      />
    {/snippet}
  </Row>
</Group>

<style>
  .estimate {
    display: inline-flex;
    align-items: baseline;
    gap: var(--s-8);
  }

  .limit {
    color: var(--fg-1);
  }

  .slider {
    flex: none;
    width: var(--set-slider-w);
  }

  .number {
    flex: none;
    width: var(--set-number-w);
  }

  .suggestion {
    display: flex;
    align-items: center;
    min-height: var(--h-control);
  }
</style>
