<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A settings row bound to the store: its inline status is the store's status for `paths`
  ("Recording restarted", "Not applied: …") unless the section gives its own, and while focus is in
  its control the recorder's answers do not overwrite what the control shows.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { settingsStore } from '../../lib/stores/settings.svelte';
  import type { StatusMessage } from '../../lib/ui/InlineStatus.svelte';
  import SettingRow from '../../lib/ui/SettingRow.svelte';

  interface Props {
    label: string;
    help?: string | undefined;
    /** Settings paths of the control (`video.fps`). */
    paths?: readonly string[];
    /** A status of the section's own, shown when the store has none for `paths`. */
    status?: StatusMessage | null;
    dim?: boolean;
    children: Snippet<[string]>;
    /** A second line under the control (occasional text buttons). */
    below?: Snippet | undefined;
  }

  let { label, help, paths = [], status = null, dim = false, children: control, below }: Props = $props();

  const shown = $derived(settingsStore.statusFor(paths) ?? status);

  function editing(on: boolean) {
    for (const p of paths) {
      if (on) settingsStore.beginEdit(p);
      else settingsStore.endEdit(p);
    }
  }
</script>

<SettingRow {label} {help} status={shown} {dim} {below} onediting={editing}>
  {#snippet children(id: string)}
    {@render control(id)}
  {/snippet}
</SettingRow>
