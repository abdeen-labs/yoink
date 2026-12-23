<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  Settings, General (ui-spec 8, 8.1). FFmpeg is the window's own (export), so its row works
  without the recorder except for choosing a path, which is a setting.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { backend, BackendError } from '../../lib/api';
  import type { FfmpegStatus } from '../../lib/api/types';
  import { ffmpegLine } from '../../lib/settings-format';
  import { settingsStore } from '../../lib/stores/settings.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import type { StatusMessage } from '../../lib/ui/InlineStatus.svelte';
  import PathText from '../../lib/ui/PathText.svelte';
  import Toggle from '../../lib/ui/Toggle.svelte';
  import Group from './Group.svelte';
  import Row from './Row.svelte';

  const s = $derived(settingsStore.view);
  const off = $derived(!settingsStore.ready);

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

<Group>
  <Row label="Start with Windows" help="Yoink is ready as soon as you sign in." paths={['general.start_with_windows']} keywords={['startup', 'launch', 'sign in']}>
    {#snippet children(id)}
      <Toggle
        checked={s.general.start_with_windows}
        aria-labelledby={id}
        disabled={off}
        onchange={(on) => settingsStore.change((x) => (x.general.start_with_windows = on))}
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
</Group>

<Group>
  <Row
    label="FFmpeg"
    help="The tool that makes thumbnails, exports and shared copies."
    wide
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
</Group>

<style>
  .ffmpeg {
    display: flex;
    flex-direction: column;
    /* The whole line, so a status goes below instead of narrowing the path. */
    flex: 1 1 100%;
    min-width: 0;
  }

  .muted {
    color: var(--fg-1);
  }

  .err {
    color: var(--err);
  }
</style>
