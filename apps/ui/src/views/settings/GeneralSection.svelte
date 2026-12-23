<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  Settings, General (ui-spec 8, 8.1). FFmpeg is the window's own (export), so its row works
  without the recorder except for choosing a path, which is a setting. The save sound is played
  by the recorder, also when it is only being tried out here.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { backend, BackendError } from '../../lib/api';
  import type { FfmpegStatus, SaveSoundKind } from '../../lib/api/types';
  import {
    ffmpegLine,
    SAVE_SOUNDS,
    saveSoundChoice,
    saveSoundLabel,
    setSaveSoundChoice,
    type SaveSoundChoice,
  } from '../../lib/settings-format';
  import { parseShareSize, SHARE_SIZES } from '../../lib/share';
  import { settingsStore } from '../../lib/stores/settings.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import type { StatusMessage } from '../../lib/ui/InlineStatus.svelte';
  import PathText from '../../lib/ui/PathText.svelte';
  import Segmented from '../../lib/ui/Segmented.svelte';
  import Select from '../../lib/ui/Select.svelte';
  import Toggle from '../../lib/ui/Toggle.svelte';
  import Row from './Row.svelte';

  const s = $derived(settingsStore.view);
  const off = $derived(!settingsStore.ready);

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

  let ffmpeg: FfmpegStatus | null = $state(null);
  let checking = $state(false);
  let ffStatus: StatusMessage | null = $state(null);

  async function recheck() {
    checking = true;
    ffStatus = null;
    try {
      // The window reads the path from settings.json: send a pending change first.
      await settingsStore.flush();
      ffmpeg = await backend.ffmpegRecheck();
    } catch (e) {
      ffStatus = { text: BackendError.from(e).message, tone: 'err', transient: true };
    } finally {
      checking = false;
    }
  }

  async function locate() {
    try {
      const file = await backend.pickFile(
        ffmpeg?.path ?? null,
        { name: 'FFmpeg', pattern: 'ffmpeg.exe' },
        'Locate ffmpeg.exe',
      );
      if (!file) return;
      settingsStore.change((x) => (x.export.ffmpeg_path = file));
      await recheck();
    } catch (e) {
      ffStatus = { text: BackendError.from(e).message, tone: 'err', transient: true };
    }
  }

  async function automatic() {
    settingsStore.change((x) => (x.export.ffmpeg_path = null));
    await recheck();
  }

  onMount(() => {
    backend.ffmpegStatus().then(
      (f) => (ffmpeg = f),
      () => {},
    );
  });
</script>

<Row label="Start with Windows" paths={['general.start_with_windows']} keywords={['startup', 'launch', 'sign in']}>
  {#snippet children(id)}
    <Toggle
      checked={s.general.start_with_windows}
      aria-labelledby={id}
      disabled={off}
      onchange={(on) => settingsStore.change((x) => (x.general.start_with_windows = on))}
    />
  {/snippet}
</Row>

<Row label="Save notification" paths={['general.save_toast']} keywords={['toast', 'popup']}>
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
<Row label="Save sound" paths={SOUND_PATHS} keywords={['play', ...SAVE_SOUNDS.map((o) => o.label)]}>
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

<Row
  label="Share size"
  help="How large a clip can be when you share it. After sharing you can pick another size for that clip."
  paths={['export.share_preset']}
  keywords={['compression', 'compress', 'quality', 'MB', 'chat', 'copy', ...SHARE_SIZES.map((o) => o.label)]}
>
  {#snippet children(id)}
    <Select
      options={SHARE_SIZES}
      value={parseShareSize(s.export.share_preset)}
      aria-labelledby={id}
      disabled={off}
      onchange={(v) => settingsStore.change((x) => (x.export.share_preset = v))}
    />
  {/snippet}
</Row>

<Row
  label="Check for updates"
  help="Once a day, Yoink asks GitHub whether there is a newer version. Nothing about you is sent."
  paths={['general.check_for_updates']}
  keywords={['version', 'update']}
>
  {#snippet children(id)}
    <Toggle
      checked={s.general.check_for_updates}
      aria-labelledby={id}
      disabled={off}
      onchange={(on) => settingsStore.change((x) => (x.general.check_for_updates = on))}
    />
  {/snippet}
</Row>

<Row
  label="FFmpeg"
  paths={['export.ffmpeg_path']}
  status={ffStatus}
  keywords={['Locate', 'Check again', 'Use automatic', 'export', 'thumbnails', 'PATH']}
>
  {#snippet children(id)}
    <span class="ffmpeg" role="group" aria-labelledby={id}>
      {#if ffmpeg === null}
        <span class="body muted">Checking…</span>
      {:else if ffmpeg.found}
        <span class="body">{ffmpegLine(ffmpeg)}</span>
        {#if ffmpeg.path}<PathText path={ffmpeg.path} size="small" muted />{/if}
      {:else}
        <span class="body err">Not found</span>
        <!-- The backend's sentence names Settings; on this page say what to do here. -->
        <span class="small muted">Choose Locate… to point to ffmpeg.exe, or put it on PATH and choose Check again.</span>
      {/if}
    </span>
  {/snippet}
  {#snippet below()}
    <Button disabled={off || checking} onclick={() => void locate()}>Locate…</Button>
    <Button variant="ghost" disabled={checking} onclick={() => void recheck()}>Check again</Button>
    {#if s.export.ffmpeg_path}
      <Button variant="ghost" disabled={off || checking} onclick={() => void automatic()}>Use automatic</Button>
    {/if}
  {/snippet}
</Row>

<style>
  .ffmpeg {
    display: flex;
    flex-direction: column;
    /* The whole line, so a status goes below instead of narrowing the path. */
    flex: 1 1 100%;
    min-width: 0;
    padding-top: calc((var(--h-control) - var(--lh-body)) / 2);
  }

  .muted {
    color: var(--fg-1);
  }

  .err {
    color: var(--err);
  }
</style>
