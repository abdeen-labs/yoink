<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The Update pill in the top bar (ui-spec 4.3), left of the recorder status, while a newer
     version is available to a copy that checks. Opens the update card. -->
<script lang="ts">
  import { updates } from '../lib/stores/update.svelte';
  import Icon from '../lib/ui/Icon.svelte';
  import UpdatePopover from './UpdatePopover.svelte';

  interface Props {
    /** Gallery only: the version shown, and a forced visual state; the pill then opens nothing. */
    demo?: { version: string; state?: string | undefined } | undefined;
  }

  let { demo }: Props = $props();

  const version = $derived(demo ? demo.version : (updates.status?.available?.version ?? ''));
  let open = $state(false);
  let button: HTMLButtonElement | undefined = $state();
</script>

<button
  type="button"
  class="pill"
  bind:this={button}
  aria-label="Update: Yoink {version} is available"
  aria-haspopup="dialog"
  aria-expanded={open}
  data-state={demo?.state}
  onclick={() => {
    if (!demo) open = !open;
  }}
>
  <span class="spark"><Icon name="sparkle" /></span>
  <span class="label">Update</span>
</button>

{#if !demo}<UpdatePopover bind:open anchor={button} />{/if}

<style>
  /* A pill like the recorder status beside it (4.1): 36 high on --bg-1, hover --bg-2; the mark's
     sparkle in --accent, then the word. */
  .pill {
    display: inline-flex;
    align-items: center;
    gap: var(--s-8);
    height: var(--status-h);
    padding: 0 var(--update-pill-pad-r) 0 var(--update-pill-pad-l);
    border: 0;
    border-radius: var(--r-pill);
    background: var(--bg-1);
    color: var(--fg-0);
    white-space: nowrap;
    flex: none;
    transition: background-color var(--t-fast) var(--ease);
  }

  .pill:hover,
  .pill[data-state~='hover'],
  .pill[aria-expanded='true'] {
    background: var(--bg-2);
  }

  .spark {
    display: flex;
    color: var(--accent);
  }
</style>
