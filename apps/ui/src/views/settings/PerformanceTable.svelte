<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The recorder's numbers in Settings, Performance (ui-spec 8), once a second while `live` and only
  while the search shows the table. It is searched like a row (8.1), by its labels, and a component
  of its own so that it belongs to its card's search scope.
-->
<script lang="ts">
  import { backend } from '../../lib/api';
  import type { Stats } from '../../lib/api/types';
  import { performanceRows } from '../../lib/settings-format';
  import { recorder } from '../../lib/stores/recorder.svelte';
  import ReadoutTable from '../../lib/ui/ReadoutTable.svelte';
  import { searchUnit } from './search.svelte';

  interface Props {
    /** The section is on screen: subscribe to `stats`. */
    live: boolean;
  }

  let { live }: Props = $props();

  let stats: Stats | null = $state(null);
  const rows = $derived(performanceRows(stats, recorder.status?.buffer ?? null));
  const table = searchUnit(() => ['Recorder performance', 'stats', 'overhead', 'load', ...rows.map((r) => r.label)]);

  $effect(() => {
    if (!live || !table.shown || !recorder.connection.connected) return;
    const offStats = backend.on('stats', (st: Stats) => (stats = st));
    const release = backend.subscribe(['stats']);
    return () => {
      offStats();
      release();
    };
  });
</script>

<ReadoutTable {rows} label="Recorder performance" hidden={!table.shown} terms={table.terms} />
