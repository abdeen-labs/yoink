<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!-- Settings, Recording (ui-spec 8, 8.1). The save sound is played by the recorder, also when it is
     only being tried out here. -->
<script lang="ts">
  import { backend, BackendError } from '../../lib/api';
  import type { DisplayInfo, SaveSoundKind } from '../../lib/api/types';
  import {
    displayLabel,
    REPLAY_MAX_S,
    REPLAY_MIN_S,
    REPLAY_PRESETS,
    replayPreset,
    SAVE_SOUNDS,
    saveSoundChoice,
    saveSoundLabel,
    setSaveSoundChoice,
    type SaveSoundChoice,
  } from '../../lib/settings-format';
  import { recorder } from '../../lib/stores/recorder.svelte';
  import { settingsStore } from '../../lib/stores/settings.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import type { StatusMessage } from '../../lib/ui/InlineStatus.svelte';
  import NumberField from '../../lib/ui/NumberField.svelte';
  import Segmented from '../../lib/ui/Segmented.svelte';
  import Select from '../../lib/ui/Select.svelte';
  import Toggle from '../../lib/ui/Toggle.svelte';
  import Group from './Group.svelte';
  import HotkeyRows from './HotkeyRows.svelte';
  import Row from './Row.svelte';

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

  const sound = $derived(saveSoundChoice(s.general));

  /** Plays a save sound once. The recorder plays it, so it is heard exactly as after a save. */
  function hear(kind: SaveSoundKind) {
    backend.request('sound.preview', { kind }).catch((e: unknown) => {
      console.warn('sound.preview failed', e);
    });
  }

  /** The two settings of the Save sound row. */
  const SOUND_PATHS = ['general.save_sound', 'general.save_sound_kind'] as const;

  function chooseSound(choice: SaveSoundChoice) {
    // Both paths, so a "Not applied" left on either goes away with the new choice.
    settingsStore.change((x) => setSaveSoundChoice(x.general, choice), SOUND_PATHS);
    if (choice !== 'off') hear(choice);
  }
</script>

<Group>
  <Row label="Recording" help="Yoink always remembers the last moments. Turn it off to take a break." status={pauseStatus} keywords={['pause', 'resume', 'on', 'off']}>
    {#snippet children(id)}
      <Toggle
        checked={buffering}
        aria-labelledby={id}
        disabled={!recorder.connection.connected || status === null || pausing}
        onchange={(on) => void setBuffering(on)}
      />
    {/snippet}
  </Row>

  <Row label="Replay length" help="How far back a clip goes." paths={['replay.seconds']} keywords={['seconds', 'duration', 'minutes', ...presetOptions.map((o) => o.label)]}>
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
    label="Only what's new"
    help="A clip starts where your last one ended, so the same moments are not saved twice."
    paths={['replay.only_new']}
    keywords={['since', 'last', 'overlap', 'repeat', 'duplicate', 'storage', 'space', 'again']}
  >
    {#snippet children(id)}
      <Toggle
        checked={s.replay.only_new}
        aria-labelledby={id}
        disabled={off}
        onchange={(on) => settingsStore.change((x) => (x.replay.only_new = on))}
      />
    {/snippet}
  </Row>
  <HotkeyRows />
</Group>

<Group title="When a clip is saved">
  <Row label="Save notification" help="A small “Yoinked!” in the corner. It is never in the clip." paths={['general.save_toast']} keywords={['toast', 'popup']}>
    {#snippet children(id)}
      <Toggle
        checked={s.general.save_toast}
        aria-labelledby={id}
        disabled={off}
        onchange={(on) => settingsStore.change((x) => (x.general.save_toast = on))}
      />
    {/snippet}
  </Row>

  <!-- One row for the switch and the choice (D-54): choosing a sound turns it on and plays it. -->
  <Row label="Save sound" help="Pick one to hear it." paths={SOUND_PATHS} keywords={['play', ...SAVE_SOUNDS.map((o) => o.label)]}>
    {#snippet children()}
      <Segmented options={SAVE_SOUNDS} value={sound} label="Save sound" disabled={off} onchange={chooseSound} />
      <Button
        icon="play"
        label={sound === 'off' ? 'Play the save sound' : `Play ${saveSoundLabel(sound)}`}
        disabled={off || sound === 'off'}
        onclick={() => sound !== 'off' && hear(sound)}
      />
    {/snippet}
  </Row>
</Group>

<Group title="Picture">
  <Row label="Display" help="The screen that is recorded." paths={['capture.display']} keywords={['monitor', 'screen', ...displayOptions.map((o) => o.label)]}>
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

  <Row label="Show cursor" help="Your mouse pointer is part of the picture." paths={['capture.cursor']} keywords={['mouse', 'pointer']}>
    {#snippet children(id)}
      <Toggle
        checked={s.capture.cursor}
        aria-labelledby={id}
        disabled={off}
        onchange={(on) => settingsStore.change((x) => (x.capture.cursor = on))}
      />
    {/snippet}
  </Row>
</Group>

<style>
  .number {
    flex: none;
    width: var(--set-seconds-w);
  }
</style>
