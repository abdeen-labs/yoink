<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The 52 px top bar (ui-spec 4), which is also the window's title bar: the mark, the wordmark
     and the view tabs on the left (the editor header in the editor), the Update pill while a newer
     version is available (4.3), the recorder status and the window controls (4.2) on the right.
     The mark pops once when a clip is saved (2.5). -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { backend } from '../lib/api';
  import { nav } from '../lib/stores/nav.svelte';
  import { updates } from '../lib/stores/update.svelte';
  import Mark from '../lib/ui/Mark.svelte';
  import EditorHeader from '../views/editor/EditorHeader.svelte';
  import RecorderStatus from './RecorderStatus.svelte';
  import UpdateButton from './UpdateButton.svelte';
  import WindowControls from './WindowControls.svelte';

  const TABS = [
    { view: 'clips', label: 'Clips', shortcut: 'Ctrl+1' },
    { view: 'settings', label: 'Settings', shortcut: 'Ctrl+2' },
  ] as const;

  /** The editor belongs to Clips. */
  const current = $derived(nav.view === 'settings' ? 'settings' : 'clips');

  let mark: Mark | undefined = $state();

  /** The mark pop, once (the gallery's button calls it too). */
  export function popMark(): void {
    mark?.pop();
  }

  onMount(() => {
    // clip.saved arrives only for a `clips` subscriber; one event per save, nothing else.
    const release = backend.subscribe(['clips']);
    const off = backend.on('clip.saved', () => mark?.pop());
    return () => {
      off();
      release();
    };
  });
</script>

<!-- The bar is the window's title bar (D-49): its empty parts, the mark and the wordmark drag the
     window and a double click there maximizes or restores it. A bare data-tauri-drag-region
     counts only for clicks on that element itself; "deep" for everything inside it. Buttons
     never drag. -->
<header class="topbar" data-tauri-drag-region>
  {#if nav.view === 'editor'}
    <EditorHeader />
  {:else}
    <div class="left" data-tauri-drag-region>
      <div class="brand" data-tauri-drag-region="deep">
        <Mark bind:this={mark} size="var(--brand-mark)" />
        <span class="wordmark title-s">Yoink</span>
      </div>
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
    </div>
  {/if}
  <div class="right" data-tauri-drag-region>
    {#if updates.offered}<UpdateButton />{/if}
    <div class="status">
      <RecorderStatus />
    </div>
    <WindowControls />
  </div>
</header>

<style>
  .topbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--s-16);
    height: var(--topbar-h);
    padding: 0 var(--topbar-pad-r) 0 var(--s-16);
    background: var(--bg-0);
    flex: none;
  }

  .left {
    display: flex;
    align-items: center;
    gap: var(--tab-gap);
    min-width: 0;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: var(--brand-gap);
    flex: none;
  }

  .wordmark {
    font-weight: var(--fw-black);
    color: var(--fg-0);
  }

  /* The tab capsule: --bg-1, padding 4, tabs 32 high. */
  .tabs {
    display: flex;
    padding: var(--tabs-pad);
    border-radius: var(--r-pill);
    background: var(--bg-1);
  }

  .tab {
    display: flex;
    align-items: center;
    height: var(--tab-h);
    padding: 0 var(--tab-pad);
    border: 0;
    border-radius: var(--r-pill);
    background: transparent;
    color: var(--fg-1);
    transition:
      background-color var(--t-fast) var(--ease),
      color var(--t-fast) var(--ease);
  }

  .tab:hover {
    color: var(--fg-0);
  }

  .tab[aria-current='page'] {
    background: var(--bg-3);
    color: var(--fg-0);
  }

  /* Keep the focused tab's ring above its neighbor. */
  .tab:focus-visible {
    position: relative;
    z-index: 1;
  }

  /* The Update pill (4.3) and the recorder status, then 12 px on the window controls (4.2). */
  .right {
    display: flex;
    align-items: center;
    gap: var(--winctl-offset);
    flex: none;
  }

  .status {
    display: flex;
    align-items: center;
    flex: none;
  }
</style>
