<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  Settings, Audio (ui-spec 8, 8.1): one block per track, then the audio bitrate. The meters run
  only while `live` (the section is on screen): the page subscribes to `meters` then and
  releases it when the section leaves the screen or the view closes. Game and Comms record
  either apps or one output device (`An output`); a track's app list is only hidden while it
  records an output, never cleared. The microphones and outputs are read when the section
  mounts (and when the recorder comes back) and when their Select gets focus, never polled.
  For the search (8.1) each track block is a scope named after the track: a query naming the
  track shows the whole block, any other shows the block's found rows under its header line,
  and a block with nothing found is hidden with the hairline before it.
-->
<script lang="ts">
  import { backend } from '../../lib/api';
  import type {
    CaptureDevice,
    CommsAudioSource,
    GameAudioSource,
    Meters,
    RenderDevice,
    TrackRole,
  } from '../../lib/api/types';
  import { dbValueText, formatDb } from '../../lib/format';
  import { DEFAULT_DEVICE, deviceOptions, sameOutput } from '../../lib/settings-format';
  import { highlightParts } from '../../lib/settings-search';
  import { recorder } from '../../lib/stores/recorder.svelte';
  import { settingsStore } from '../../lib/stores/settings.svelte';
  import AppList from '../../lib/ui/AppList.svelte';
  import Badge from '../../lib/ui/Badge.svelte';
  import Meter from '../../lib/ui/Meter.svelte';
  import NumberField from '../../lib/ui/NumberField.svelte';
  import Segmented from '../../lib/ui/Segmented.svelte';
  import Select from '../../lib/ui/Select.svelte';
  import Slider from '../../lib/ui/Slider.svelte';
  import Toggle from '../../lib/ui/Toggle.svelte';
  import Row from './Row.svelte';
  import { currentScope } from './search.svelte';
  import SearchScopeProvider from './SearchScopeProvider.svelte';
  import { listSessions } from './sessions';

  interface Props {
    /** The section is on screen: run the meters. */
    live: boolean;
  }

  let { live }: Props = $props();

  const s = $derived(settingsStore.view);
  const off = $derived(!settingsStore.ready);
  const connected = $derived(recorder.connection.connected);

  const TRACKS: readonly { role: TrackRole; name: string }[] = [
    { role: 'game', name: 'Game' },
    { role: 'comms', name: 'Comms' },
    { role: 'mic', name: 'Mic' },
  ];

  function enabled(role: TrackRole): boolean {
    return s.audio[role].enabled;
  }

  function trackStatus(role: TrackRole): string {
    if (!enabled(role)) return 'Off';
    return recorder.status?.audio[role].description ?? '';
  }

  // Search scopes: one per track, named after it, and one for the audio bitrate.
  const section = currentScope();
  const scopes = {
    game: section.child(['Game']),
    comms: section.child(['Comms']),
    mic: section.child(['Mic']),
    bitrate: section.child([]),
  };
  /** A track's header line, with its meter, is on screen. */
  const metersShown = $derived(scopes.game.shown || scopes.comms.shown || scopes.mic.shown);

  // Meter instances: written to from the meters event, never rendered from.
  const meters: Partial<Record<TrackRole, Meter>> = $state({});
  $effect(() => {
    if (!live || !connected || !metersShown) return;
    const offMeters = backend.on('meters', (m: Meters) => {
      for (const t of TRACKS) {
        // A switched-off track's meter stays empty: no level and no hold tick.
        if (enabled(t.role)) meters[t.role]?.set(Math.max(m[t.role][0], m[t.role][1]));
        else meters[t.role]?.reset();
      }
    });
    const release = backend.subscribe(['meters']);
    return () => {
      offMeters();
      release();
      for (const t of TRACKS) meters[t.role]?.reset();
    };
  });

  const gameSources: { value: GameAudioSource; label: string }[] = [
    { value: 'all_other', label: 'All apps except Comms' },
    { value: 'device', label: 'An output' },
  ];
  const commsSources: { value: CommsAudioSource; label: string }[] = [
    { value: 'apps', label: 'Chosen apps' },
    { value: 'device', label: 'An output' },
  ];
  const bitrateOptions = [96, 128, 160, 192].map((v) => ({ value: v, label: String(v) }));

  // Names seen in this window, so a device unplugged later is still listed by its name.
  let devices: CaptureDevice[] = $state([]);
  const knownNames = new Map<string, string>();
  function refreshDevices() {
    backend.request('audio.capture_devices').then(
      (list) => {
        for (const d of list) knownNames.set(d.id, d.name);
        devices = list;
      },
      () => {},
    );
  }
  const micChoices = $derived(deviceOptions(devices, s.audio.mic.device, knownNames));

  let outputs: RenderDevice[] = $state([]);
  const knownOutputs = new Map<string, string>();
  function refreshOutputs() {
    backend.request('audio.render_devices').then(
      (list) => {
        for (const d of list) knownOutputs.set(d.id, d.name);
        outputs = list;
      },
      () => {},
    );
  }
  const gameOutputs = $derived(deviceOptions(outputs, s.audio.game.device, knownOutputs));
  const commsOutputs = $derived(deviceOptions(outputs, s.audio.comms.device, knownOutputs));
  const sameSound = $derived(sameOutput(s.audio.game, s.audio.comms, outputs));

  // When the section mounts and whenever the recorder (re)connects.
  $effect(() => {
    if (!connected) return;
    refreshDevices();
    refreshOutputs();
  });
</script>

{#snippet output(role: 'game' | 'comms', options: { value: string; label: string }[], warn: boolean)}
  <Row
    label="Output"
    paths={[`audio.${role}.device`]}
    dim={!enabled(role)}
    keywords={['Records everything that plays on this output.', 'device', 'Wave Link', 'Sonar', 'Voicemeeter', ...options.map((o) => o.label)]}
  >
    {#snippet children(id)}
      <Select
        {options}
        value={s.audio[role].device ?? DEFAULT_DEVICE}
        aria-labelledby={id}
        disabled={off}
        onfocus={refreshOutputs}
        onchange={(v) => settingsStore.change((x) => (x.audio[role].device = v === DEFAULT_DEVICE ? null : v))}
      />
    {/snippet}
    {#snippet below()}
      <span class="small help" class:dim={!enabled(role)}>Records everything that plays on this output.</span>
      {#if warn}
        <span class="small warn">Game and Comms record the same output, so both tracks hold the same sound.</span>
      {/if}
    {/snippet}
  </Row>
{/snippet}

{#snippet header(role: TrackRole, name: string)}
  <div class="track-head">
    <Badge track={role} />
    <span class="label name"
      >{#each highlightParts(name, section.search.terms) as part, i (i)}{#if part.hit}<mark class="hit">{part.text}</mark
          >{:else}{part.text}{/if}{/each}</span
    >
    <span class="small track-status">{trackStatus(role)}</span>
    <span class="meter"><Meter bind:this={meters[role]} tone={role} label="{name} level" /></span>
    <Toggle
      checked={enabled(role)}
      label="Record the {name} track"
      disabled={off}
      onchange={(on) => settingsStore.change((x) => (x.audio[role].enabled = on))}
    />
  </div>
{/snippet}

<div class="group" hidden={!scopes.game.shown}>
  <SearchScopeProvider scope={scopes.game}>
  {@render header('game', 'Game')}
  <Row label="Source" paths={['audio.game.source']} dim={!enabled('game')} keywords={['chat', 'voice', ...gameSources.map((o) => o.label)]}>
    {#snippet children()}
      <Segmented
        options={gameSources}
        value={s.audio.game.source}
        label="Game track source"
        disabled={off}
        onchange={(v) => settingsStore.change((x) => (x.audio.game.source = v))}
      />
    {/snippet}
  </Row>
  {#if s.audio.game.source === 'device'}
    {@render output('game', gameOutputs, false)}
  {:else}
    <Row
      label="Never record"
      help="Audio routers such as Wave Link, Sonar and Voicemeeter are always skipped."
      paths={['audio.game.exclude']}
      dim={!enabled('game')}
      keywords={['Add app', 'exclude', 'apps', 'exe', 'router']}
    >
      {#snippet children(id)}
        <AppList
          apps={s.audio.game.exclude}
          label="Never record"
          aria-labelledby={id}
          sessions={listSessions}
          disabled={off}
          onchange={(apps) => settingsStore.change((x) => (x.audio.game.exclude = apps))}
        />
      {/snippet}
    </Row>
  {/if}
  </SearchScopeProvider>
</div>

<div class="group" hidden={!scopes.comms.shown}>
  <SearchScopeProvider scope={scopes.comms}>
  {@render header('comms', 'Comms')}
  <Row label="Source" paths={['audio.comms.source']} dim={!enabled('comms')} keywords={commsSources.map((o) => o.label)}>
    {#snippet children()}
      <Segmented
        options={commsSources}
        value={s.audio.comms.source}
        label="Comms track source"
        disabled={off}
        onchange={(v) => settingsStore.change((x) => (x.audio.comms.source = v))}
      />
    {/snippet}
  </Row>
  {#if s.audio.comms.source === 'device'}
    {@render output('comms', commsOutputs, sameSound)}
  {:else}
    <Row label="Apps" paths={['audio.comms.apps']} dim={!enabled('comms')} keywords={['Chosen apps', 'Add app', 'chat', 'voice', 'Discord', 'exe']}>
      {#snippet children(id)}
        <AppList
          apps={s.audio.comms.apps}
          label="Comms apps"
          aria-labelledby={id}
          sessions={listSessions}
          disabled={off}
          onchange={(apps) => settingsStore.change((x) => (x.audio.comms.apps = apps))}
        />
      {/snippet}
    </Row>
  {/if}
  </SearchScopeProvider>
</div>

<div class="group" hidden={!scopes.mic.shown}>
  <SearchScopeProvider scope={scopes.mic}>
  {@render header('mic', 'Mic')}
  <Row label="Device" paths={['audio.mic.device']} dim={!enabled('mic')} keywords={['microphone', 'input', ...micChoices.map((o) => o.label)]}>
    {#snippet children(id)}
      <Select
        options={micChoices}
        value={s.audio.mic.device ?? DEFAULT_DEVICE}
        aria-labelledby={id}
        disabled={off}
        onfocus={refreshDevices}
        onchange={(v) => settingsStore.change((x) => (x.audio.mic.device = v === DEFAULT_DEVICE ? null : v))}
      />
    {/snippet}
  </Row>
  <Row label="Gain" paths={['audio.mic.gain_db']} dim={!enabled('mic')} keywords={['microphone', 'volume', 'level', 'dB', 'decibels']}>
    {#snippet children(id)}
      <span class="slider">
        <Slider
          value={s.audio.mic.gain_db}
          min={-20}
          max={20}
          step={1}
          fineStep={0.1}
          homeValue={0}
          resetValue={0}
          ticks={[0]}
          snaps={[0]}
          aria-labelledby={id}
          valueText={(v) => dbValueText(v)}
          disabled={off}
          oninput={(v) => settingsStore.change((x) => (x.audio.mic.gain_db = v))}
        />
      </span>
      <span class="number">
        <NumberField
          value={s.audio.mic.gain_db}
          min={-20}
          max={20}
          step={1}
          fineStep={0.1}
          decimals={1}
          format={(v) => formatDb(v).replace(' dB', '')}
          unit="dB"
          label="Mic gain in decibels"
          valueText={(v) => dbValueText(v)}
          disabled={off}
          onchange={(v) => settingsStore.change((x) => (x.audio.mic.gain_db = v))}
        />
      </span>
    {/snippet}
  </Row>
  </SearchScopeProvider>
</div>

<div class="group" hidden={!scopes.bitrate.shown}>
  <SearchScopeProvider scope={scopes.bitrate}>
  <Row label="Audio bitrate" paths={['audio.bitrate_kbps']} keywords={['kbps', 'quality', ...bitrateOptions.map((o) => o.label)]}>
    {#snippet children()}
      <Segmented
        options={bitrateOptions}
        value={s.audio.bitrate_kbps}
        label="Audio bitrate in kilobits per second"
        disabled={off}
        onchange={(v) => settingsStore.change((x) => (x.audio.bitrate_kbps = v))}
      />
      <span class="small unit">kbps</span>
    {/snippet}
  </Row>
  </SearchScopeProvider>
</div>

<style>
  /* A group of rows that belong to one thing (a track, then the audio bitrate): split from the
     one before by a hairline with 16 px above (the rows' gap) and below. */
  .group {
    display: flex;
    flex-direction: column;
    gap: var(--set-row-gap);
  }

  .group[hidden] {
    display: none;
  }

  /* Between shown groups only, so a hidden group leaves no hairline behind (8.1, search). */
  .group:not([hidden]) ~ .group:not([hidden]) {
    padding-top: var(--set-group-gap);
    border-top: var(--hairline) solid var(--line-1);
  }

  /* The track's line: badge, name, status, then at the right the meter and the Toggle. */
  .track-head {
    display: flex;
    align-items: center;
    gap: var(--set-track-gap);
    min-height: var(--h-control);
    min-width: 0;
  }

  .name {
    flex: none;
    color: var(--fg-0);
  }

  /* A found term (8.1), as in the rows. */
  .hit {
    border-radius: var(--set-hit-r);
    background: var(--set-hit-bg);
    color: inherit;
  }

  .track-status {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--fg-1);
  }

  .meter {
    display: flex;
    flex: none;
    width: var(--set-meter-w);
    margin: 0 var(--set-meter-gap) 0 var(--set-track-gap);
  }

  .slider {
    flex: none;
    width: var(--set-slider-w);
  }

  .number {
    flex: none;
    width: var(--set-number-w);
  }

  .unit {
    color: var(--fg-1);
  }

  /* The lines under an Output Select (8.1): the help, then the same-output warning, each a line
     of its own. */
  .help,
  .warn {
    flex-basis: 100%;
  }

  .help {
    color: var(--fg-1);
  }

  .help.dim {
    color: var(--fg-3);
  }

  .warn {
    color: var(--warn);
  }
</style>
