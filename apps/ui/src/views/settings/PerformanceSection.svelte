<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  Settings, Performance (ui-spec 8, 8.1): the recorder's numbers once a second while the section
  is on screen (`stats` is subscribed only then, and only while the search shows the table), and
  the GPU priority.
-->
<script lang="ts">
  import { backend } from '../../lib/api';
  import type { GpuPriority, Stats } from '../../lib/api/types';
  import { performanceRows } from '../../lib/settings-format';
  import { recorder } from '../../lib/stores/recorder.svelte';
  import { settingsStore } from '../../lib/stores/settings.svelte';
  import ReadoutTable from '../../lib/ui/ReadoutTable.svelte';
  import Segmented from '../../lib/ui/Segmented.svelte';
  import Row from './Row.svelte';
  import { searchUnit } from './search.svelte';

  interface Props {
    /** The section is on screen: subscribe to `stats`. */
    live: boolean;
  }

  let { live }: Props = $props();

  const s = $derived(settingsStore.view);
  const off = $derived(!settingsStore.ready);

  let stats: Stats | null = $state(null);
  // The table is searched like a row (8.1), by its labels.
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

  const rows = $derived(performanceRows(stats, recorder.status?.buffer ?? null));

  const priorityOptions: { value: GpuPriority; label: string }[] = [
    { value: 'low', label: 'Low' },
    { value: 'normal', label: 'Normal' },
  ];
</script>

<ReadoutTable {rows} label="Recorder performance" hidden={!table.shown} terms={table.terms} />

<Row
  label="GPU priority"
  help="Low keeps Yoink out of the game's way. Use Normal if clips stutter when the GPU is at its limit."
  paths={['performance.gpu_priority']}
  keywords={priorityOptions.map((o) => o.label)}
>
  {#snippet children()}
    <Segmented
      options={priorityOptions}
      value={s.performance.gpu_priority}
      label="GPU priority"
      disabled={off}
      onchange={(v) => settingsStore.change((x) => (x.performance.gpu_priority = v))}
    />
  {/snippet}
</Row>
