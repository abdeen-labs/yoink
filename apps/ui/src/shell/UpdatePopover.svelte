<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The popover around the update card (ui-spec 4.3), opened by the top bar's Update pill and by
     Settings, About's `Update…`. -->
<script lang="ts">
  import Popover from '../lib/ui/Popover.svelte';
  import type { Anchor, Placement } from '../lib/ui/floating';
  import UpdateCard from './UpdateCard.svelte';

  interface Props {
    open?: boolean;
    anchor: Anchor | undefined;
    placement?: Placement;
  }

  let { open = $bindable(false), anchor, placement = 'bottom-end' }: Props = $props();
</script>

<Popover bind:open {anchor} {placement} label="Update">
  <UpdateCard onlater={() => (open = false)} />
</Popover>
