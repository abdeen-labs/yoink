<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The hotkeys' rows in Settings, Recording (ui-spec 8, 8.1): the one that saves a clip, its mode, and the optional one
  that opens the clips folder. Capture in either field suspends both hotkeys, so pressing one only sets it; leaving
  capture (or the view) restores them.
-->
<script lang="ts">
  import { onDestroy } from 'svelte';
  import { backend, BackendError } from '../../lib/api';
  import type { HotkeyMode, HotkeyStatus } from '../../lib/api/types';
  import { recorder } from '../../lib/stores/recorder.svelte';
  import { settingsStore } from '../../lib/stores/settings.svelte';
  import HotkeyField, { type HotkeyCheck } from '../../lib/ui/HotkeyField.svelte';
  import type { StatusMessage } from '../../lib/ui/InlineStatus.svelte';
  import Segmented from '../../lib/ui/Segmented.svelte';
  import Row from './Row.svelte';

  const DEFAULT_HOTKEY = 'Alt+S';

  const s = $derived(settingsStore.view);
  const off = $derived(!settingsStore.ready);

  let capturing = $state(false);
  let suspended = false;
  let refusal: string | null = $state(null);
  let folderRefusal: string | null = $state(null);

  function suspend(on: boolean) {
    if (on === suspended) return;
    suspended = on;
    backend.request('hotkey.suspend', { suspended: on }).catch((e: unknown) => {
      console.warn('hotkey.suspend failed', e);
    });
  }

  function oncapture(active: boolean) {
    capturing = active;
    suspend(active);
  }

  // The view closing in the middle of a capture restores the hotkeys too.
  onDestroy(() => suspend(false));

  /** The recorder's rules, and not the combination the other hotkey has (`taken` says so). */
  async function check(text: string, other: string | null, taken: string): Promise<HotkeyCheck> {
    try {
      const r = await backend.hotkeyCheck(text);
      if (r.canonical === other) return { ok: false, message: taken };
      return { ok: true, canonical: r.canonical };
    } catch (e) {
      return { ok: false, message: BackendError.from(e).message };
    }
  }

  /** The registration result, once the recorder runs the combination and mode shown. */
  function result(hk: HotkeyStatus | null | undefined, combo: string | null, mode: HotkeyMode): StatusMessage | null {
    if (capturing || !hk || !recorder.connection.connected) return null;
    if (hk.combo !== combo || hk.mode !== mode) return null;
    return hk.registered
      ? { text: 'Registered', tone: 'ok' }
      : { text: 'In use by another app', tone: 'err' };
  }

  const status: StatusMessage | null = $derived(
    refusal ? { text: refusal, tone: 'err' } : result(recorder.status?.hotkey, s.replay.hotkey, s.replay.hotkey_mode),
  );
  const folderStatus: StatusMessage | null = $derived(
    folderRefusal
      ? { text: folderRefusal, tone: 'err' }
      : result(recorder.status?.folder_hotkey, s.replay.folder_hotkey, 'register'),
  );

  const modeOptions: { value: HotkeyMode; label: string }[] = [
    { value: 'register', label: 'Standard' },
    { value: 'hook', label: 'Compatibility' },
  ];
</script>

<Row
  label="Hotkey"
  help="Global shortcut to save a clip. Click to change."
  paths={['replay.hotkey']}
  {status}
  keywords={['Save replay', 'shortcut', 'key', 'clip', s.replay.hotkey]}
>
  {#snippet children(id)}
    <HotkeyField
      value={s.replay.hotkey}
      defaultValue={DEFAULT_HOTKEY}
      check={(text) => check(text, s.replay.folder_hotkey, 'Already assigned to Clips folder hotkey')}
      aria-labelledby={id}
      disabled={off}
      {oncapture}
      onmessage={(m) => (refusal = m)}
      onchange={(combo) => settingsStore.change((x) => (x.replay.hotkey = combo))}
    />
  {/snippet}
</Row>

<Row
  label="Hotkey mode"
  help="Switch to Compatibility if a game blocks the hotkey."
  paths={['replay.hotkey_mode']}
  keywords={modeOptions.map((o) => o.label)}
>
  {#snippet children()}
    <Segmented
      options={modeOptions}
      value={s.replay.hotkey_mode}
      label="Hotkey mode"
      disabled={off}
      onchange={(v) => settingsStore.change((x) => (x.replay.hotkey_mode = v))}
    />
  {/snippet}
</Row>

<Row
  label="Clips folder hotkey"
  help="Open your clips folder from anywhere. Press Backspace to clear."
  paths={['replay.folder_hotkey']}
  status={folderStatus}
  keywords={['shortcut', 'key', 'open', 'exports', s.replay.folder_hotkey]}
>
  {#snippet children(id)}
    <HotkeyField
      value={s.replay.folder_hotkey ?? ''}
      defaultValue=""
      check={(text) => check(text, s.replay.hotkey, 'Already assigned to Save hotkey')}
      aria-labelledby={id}
      disabled={off}
      {oncapture}
      onmessage={(m) => (folderRefusal = m)}
      onchange={(combo) => settingsStore.change((x) => (x.replay.folder_hotkey = combo || null))}
    />
  {/snippet}
</Row>
