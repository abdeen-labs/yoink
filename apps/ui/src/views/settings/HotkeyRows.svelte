<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The hotkey's rows in Settings, Recording (ui-spec 8, 8.1). Capture suspends the registered hotkey so pressing it does
  not save a clip; leaving capture (or the view) restores it.
-->
<script lang="ts">
  import { onDestroy } from 'svelte';
  import { backend, BackendError } from '../../lib/api';
  import type { HotkeyMode } from '../../lib/api/types';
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

  // The view closing in the middle of a capture restores the hotkey too.
  onDestroy(() => suspend(false));

  async function check(text: string): Promise<HotkeyCheck> {
    try {
      const r = await backend.hotkeyCheck(text);
      return { ok: true, canonical: r.canonical };
    } catch (e) {
      return { ok: false, message: BackendError.from(e).message };
    }
  }

  // The registration result, once the recorder runs the combination shown.
  const hk = $derived(recorder.status?.hotkey ?? null);
  const status: StatusMessage | null = $derived.by(() => {
    if (refusal) return { text: refusal, tone: 'err' };
    if (capturing || !hk || !recorder.connection.connected) return null;
    if (hk.combo !== s.replay.hotkey || hk.mode !== s.replay.hotkey_mode) return null;
    return hk.registered
      ? { text: 'Registered', tone: 'ok' }
      : { text: 'In use by another app', tone: 'err' };
  });

  const modeOptions: { value: HotkeyMode; label: string }[] = [
    { value: 'register', label: 'Standard' },
    { value: 'hook', label: 'Compatibility' },
  ];
</script>

<Row
  label="Hotkey"
  help="Press it any time to save a clip. Click it to change it."
  paths={['replay.hotkey']}
  {status}
  keywords={['Save replay', 'shortcut', 'key', 'clip', s.replay.hotkey]}
>
  {#snippet children(id)}
    <HotkeyField
      value={s.replay.hotkey}
      defaultValue={DEFAULT_HOTKEY}
      {check}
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
  help="Use Compatibility if a game swallows the hotkey."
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
