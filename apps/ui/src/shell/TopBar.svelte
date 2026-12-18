<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The 44 px top bar: view tabs on the left (the editor header in the editor), the recorder
     status on the right (ui-spec 4). -->
<script lang="ts">
  import { nav } from '../lib/stores/nav.svelte';
  import EditorHeader from '../views/editor/EditorHeader.svelte';
  import RecorderStatus from './RecorderStatus.svelte';

  const TABS = [
    { view: 'clips', label: 'Clips', shortcut: 'Ctrl+1' },
    { view: 'settings', label: 'Settings', shortcut: 'Ctrl+2' },
  ] as const;

  /** The editor belongs to Clips. */
  const current = $derived(nav.view === 'settings' ? 'settings' : 'clips');
</script>

<header class="topbar">
  {#if nav.view === 'editor'}
    <EditorHeader />
  {:else}
    <nav class="tabs" aria-label="Views">
      {#each TABS as tab (tab.view)}
        <button
          type="button"
          class="tab label"
          aria-current={current === tab.view ? 'page' : undefined}
          aria-keyshortcuts={tab.shortcut}
          onclick={() => nav.go(tab.view)}
        >
          {tab.label}
        </button>
      {/each}
    </nav>
  {/if}
  <div class="status">
    <RecorderStatus />
  </div>
</header>

<style>
  .topbar {
    display: flex;
    align-items: stretch;
    justify-content: space-between;
    height: var(--topbar-h);
    padding: 0 var(--s-16);
    border-bottom: var(--hairline) solid var(--line-1);
    background: var(--bg-0);
    flex: none;
  }

  .tabs {
    display: flex;
    align-items: flex-start;
    gap: var(--tab-gap);
    padding-top: var(--s-8);
  }

  /* A 28 px button 8 px from the top, so the focus ring fits inside the bar. */
  .tab {
    position: relative;
    display: flex;
    align-items: center;
    height: var(--control-h);
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--fg-1);
    transition: color var(--t-fast) var(--ease);
  }

  .tab:hover {
    color: var(--fg-0);
  }

  .tab[aria-current='page'] {
    color: var(--fg-0);
  }

  /* 2 px accent underline flush with the bar's bottom edge (over the hairline). */
  .tab[aria-current='page']::after {
    content: '';
    position: absolute;
    left: 0;
    right: 0;
    bottom: calc(var(--control-h) + var(--s-8) - var(--topbar-h));
    height: var(--tab-underline);
    background: var(--accent);
  }

  .status {
    display: flex;
    align-items: flex-start;
    padding-top: var(--s-8);
  }
</style>
