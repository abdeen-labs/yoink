<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A settings row bound to the store: its inline status is the store's status for `paths`
  ("Recording restarted", "Not applied: …") unless the section gives its own, and while focus is in
  its control the recorder's answers do not overwrite what the control shows. The row is a unit of
  the settings search (8.1), found by its label, help and `keywords` (the words on its options)
  together with its section's title and its track's name.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { settingsStore } from '../../lib/stores/settings.svelte';
  import type { StatusMessage } from '../../lib/ui/InlineStatus.svelte';
  import SettingRow from '../../lib/ui/SettingRow.svelte';
  import { searchUnit } from './search.svelte';

  interface Props {
    label: string;
    help?: string | undefined;
    /** Settings paths of the control (`video.fps`). */
    paths?: readonly string[];
    /** A status of the section's own, shown when the store has none for `paths`. */
    status?: StatusMessage | null;
    dim?: boolean;
    /** The control takes the whole width under the label. */
    wide?: boolean;
    children: Snippet<[string]>;
    /** A second line under the control (occasional text buttons). */
    below?: Snippet | undefined;
    /** More words the search finds the row by: the words on its options, other names for it. */
    keywords?: readonly (string | null | undefined)[];
  }

  let { label, help, paths = [], status = null, dim = false, wide = false, children: control, below, keywords = [] }: Props = $props();

  const search = searchUnit(() => [label, help, ...keywords]);

  const shown = $derived(settingsStore.statusFor(paths) ?? status);

  function editing(on: boolean) {
    for (const p of paths) {
      if (on) settingsStore.beginEdit(p);
      else settingsStore.endEdit(p);
    }
  }
</script>

<SettingRow {label} {help} status={shown} {dim} {wide} {below} onediting={editing} hidden={!search.shown} terms={search.terms}>
  {#snippet children(id: string)}
    {@render control(id)}
  {/snippet}
</SettingRow>
