<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- Settings, Recording (ui-spec 8, 8.1). -->
<script lang="ts">
  import { backend, BackendError } from '../../lib/api';
  import type { CaptureWhen, DisplayInfo } from '../../lib/api/types';
  import {
    displayLabel,
    REPLAY_MAX_S,
    REPLAY_MIN_S,
    REPLAY_PRESETS,
    replayPreset,
  } from '../../lib/settings-format';
  import { recorder } from '../../lib/stores/recorder.svelte';
  import { settingsStore } from '../../lib/stores/settings.svelte';
  import { fixToggleLabel, SETTINGS_HELP, SETTINGS_KEYWORDS, SETTINGS_LABEL } from '../../lib/fullscreen';
  import AppList from '../../lib/ui/AppList.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import FullscreenFix from '../../lib/ui/FullscreenFix.svelte';
  import type { StatusMessage } from '../../lib/ui/InlineStatus.svelte';
  import NumberField from '../../lib/ui/NumberField.svelte';
  import Segmented from '../../lib/ui/Segmented.svelte';
  import Select from '../../lib/ui/Select.svelte';
  import Toggle from '../../lib/ui/Toggle.svelte';
  import Row from './Row.svelte';
  import { listSessions } from './sessions';

  interface Props {
    displays: DisplayInfo[];
    /** Reads the display list again (the Select is about to open). */
    refreshDisplays: () => void;
  }

  let { displays, refreshDisplays }: Props = $props();

  const s = $derived(settingsStore.view);
  const off = $derived(!settingsStore.ready);

  // Recording on or off is the pause state, not a setting.
  const status = $derived(recorder.status);
  const buffering = $derived(!(status?.state === 'paused' && status.paused_reason === 'user'));
  let pauseStatus: StatusMessage | null = $state(null);
  let pausing = $state(false);

  async function setBuffering(on: boolean) {
    pausing = true;
    pauseStatus = null;
    try {
      recorder.setStatus(await backend.request('buffer.set_paused', { paused: !on }));
    } catch (e) {
      pauseStatus = { text: `Not applied: ${BackendError.from(e).message}`, tone: 'err' };
    } finally {
      pausing = false;
    }
  }

  const presetOptions = REPLAY_PRESETS.map((p) => ({ value: p.value, label: p.label }));
  const whenOptions: { value: CaptureWhen; label: string }[] = [
    { value: 'always', label: 'Always' },
    { value: 'games_only', label: 'Only in games' },
  ];

  // Names of the displays seen while the page is open, for one that is later unplugged.
  const knownDisplays = new Map<string, string>();
  const displayOptions = $derived.by(() => {
    const out = [{ value: 'auto', label: 'Auto: follow the game' }];
    displays.forEach((d, i) => {
      const label = displayLabel(d, i);
      knownDisplays.set(d.id, label);
      out.push({ value: d.id, label });
    });
    const chosen = s.capture.display;
    if (chosen !== 'auto' && !displays.some((d) => d.id === chosen)) {
      out.push({ value: chosen, label: `${knownDisplays.get(chosen) ?? chosen} (not connected)` });
    }
    return out;
  });

  // Displays are loaded by Settings.svelte when the recorder connects.

  // Fullscreen games (D-59): the fix steps, expanded in place.
  let fixOpen = $state(false);
  const fixId = $props.id();
</script>

<Row label="Recording" status={pauseStatus} keywords={['pause', 'resume', 'on', 'off']}>
  {#snippet children(id)}
    <Toggle
      checked={buffering}
      aria-labelledby={id}
      disabled={!recorder.connection.connected || status === null || pausing}
      onchange={(on) => void setBuffering(on)}
    />
  {/snippet}
</Row>

<Row label="Replay length" paths={['replay.seconds']} keywords={['seconds', 'duration', 'minutes', ...presetOptions.map((o) => o.label)]}>
  {#snippet children(id)}
    <Segmented
      options={presetOptions}
      value={replayPreset(s.replay.seconds) ?? 0}
      label="Replay length presets"
      disabled={off}
      onchange={(v) => settingsStore.change((x) => (x.replay.seconds = v))}
    />
    <span class="number">
      <NumberField
        value={s.replay.seconds}
        min={REPLAY_MIN_S}
        max={REPLAY_MAX_S}
        step={5}
        fineStep={1}
        unit="s"
        aria-labelledby={id}
        disabled={off}
        onchange={(v) => settingsStore.change((x) => (x.replay.seconds = v))}
      />
    </span>
  {/snippet}
</Row>

<Row
  label="When to record"
  help="Only in games waits until a game is in front."
  paths={['capture.when']}
  keywords={whenOptions.map((o) => o.label)}
>
  {#snippet children()}
    <Segmented
      options={whenOptions}
      value={s.capture.when}
      label="When to record"
      disabled={off}
      onchange={(v) => settingsStore.change((x) => (x.capture.when = v))}
    />
  {/snippet}
</Row>

<Row label="Always a game" help="For games Yoink does not recognize." paths={['games.always']} keywords={['Add app', 'exe', 'detection']}>
  {#snippet children(id)}
    <AppList
      apps={s.games.always}
      label="Always a game"
      aria-labelledby={id}
      sessions={listSessions}
      disabled={off}
      onchange={(apps) => settingsStore.change((x) => (x.games.always = apps))}
    />
  {/snippet}
</Row>

<Row label="Never a game" help="For programs Yoink wrongly takes for games." paths={['games.never']} keywords={['Add app', 'exe', 'detection']}>
  {#snippet children(id)}
    <AppList
      apps={s.games.never}
      label="Never a game"
      aria-labelledby={id}
      sessions={listSessions}
      disabled={off}
      onchange={(apps) => settingsStore.change((x) => (x.games.never = apps))}
    />
  {/snippet}
</Row>

<Row label="Display" paths={['capture.display']} keywords={['monitor', 'screen', ...displayOptions.map((o) => o.label)]}>
  {#snippet children(id)}
    <Select
      options={displayOptions}
      value={s.capture.display}
      aria-labelledby={id}
      disabled={off}
      onfocus={refreshDisplays}
      onchange={(v) => settingsStore.change((x) => (x.capture.display = v))}
    />
  {/snippet}
</Row>

<Row label="Show cursor" paths={['capture.cursor']} keywords={['mouse', 'pointer']}>
  {#snippet children(id)}
    <Toggle
      checked={s.capture.cursor}
      aria-labelledby={id}
      disabled={off}
      onchange={(on) => settingsStore.change((x) => (x.capture.cursor = on))}
    />
  {/snippet}
</Row>

<Row label={SETTINGS_LABEL} help={SETTINGS_HELP} keywords={SETTINGS_KEYWORDS}>
  {#snippet children(id)}
    <Button
      variant="ghost"
      icon="chevron-down"
      aria-describedby={id}
      aria-expanded={fixOpen}
      aria-controls="fullscreen-steps-{fixId}"
      onclick={() => (fixOpen = !fixOpen)}
    >
      {fixToggleLabel(fixOpen)}
    </Button>
  {/snippet}
  {#snippet below()}
    {#if fixOpen}
      <div class="steps" id="fullscreen-steps-{fixId}"><FullscreenFix bind:open={fixOpen} toggle={false} /></div>
    {/if}
  {/snippet}
</Row>

<style>
  .steps {
    max-width: var(--set-steps-w);
  }


  .number {
    flex: none;
    width: var(--set-seconds-w);
  }
</style>
