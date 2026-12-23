<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!-- Settings, Performance (ui-spec 8, 8.1): the GPU priority and the recorder's numbers. -->
<script lang="ts">
  import type { GpuPriority } from '../../lib/api/types';
  import { settingsStore } from '../../lib/stores/settings.svelte';
  import Segmented from '../../lib/ui/Segmented.svelte';
  import Group from './Group.svelte';
  import PerformanceTable from './PerformanceTable.svelte';
  import Row from './Row.svelte';

  interface Props {
    /** The section is on screen: run the numbers. */
    live: boolean;
  }

  let { live }: Props = $props();

  const s = $derived(settingsStore.view);
  const off = $derived(!settingsStore.ready);

  const priorityOptions: { value: GpuPriority; label: string }[] = [
    { value: 'low', label: 'Low' },
    { value: 'normal', label: 'Normal' },
  ];
</script>

<Group>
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
</Group>

<Group title="Right now">
  <PerformanceTable {live} />
</Group>
