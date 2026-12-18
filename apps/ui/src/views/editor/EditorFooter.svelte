<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The editor footer (ui-spec 6.2): selection length, shortcut hints, estimated size. -->
<script lang="ts">
  import { formatBytes, formatDurationPrecise } from '../../lib/format';
  import { editor } from '../../lib/stores/editor.svelte';
  import Keys from '../../lib/ui/Keys.svelte';

  const range = $derived(editor.range);
  const selection = $derived(Math.max(0, range.out_s - range.in_s));
  const duration = $derived(editor.duration);
  /** Full quality is a stream copy: the clip's bytes in proportion to the selection. */
  const estimate = $derived(
    editor.open && duration > 0 ? formatBytes((editor.open.clip.bytes * selection) / duration) : null,
  );
</script>

<footer class="footer small">
  <span class="selection">
    Selection <span class="num value">{formatDurationPrecise(selection)}</span> of
    <span class="num value">{formatDurationPrecise(duration)}</span>
  </span>
  <span class="hints" aria-hidden="true">
    <Keys combo="Space" /> play · <Keys combo="I" /><Keys combo="O" /> trim · <Keys combo="←" /><Keys combo="→" /> frame
  </span>
  <span class="estimate">
    {#if estimate}<span class="sr-only">Estimated size at full quality</span>≈ <span class="num value">{estimate}</span>{/if}
  </span>
</footer>

<style>
  .footer {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    align-items: center;
    height: var(--editor-footer-h);
    padding: 0 var(--s-16);
    flex: none;
    color: var(--fg-1);
    white-space: nowrap;
  }

  .value {
    color: var(--fg-0);
  }

  .hints {
    display: inline-flex;
    align-items: center;
    gap: var(--s-4);
    color: var(--fg-2);
  }

  .estimate {
    justify-self: end;
  }
</style>
