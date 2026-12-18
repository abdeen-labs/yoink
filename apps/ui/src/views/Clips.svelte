<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The clip library (ui-spec 5). For now: the page frame (toolbar and grid area) and the empty
  state. The library task fills in scanning, the grid and its interactions.
-->
<script lang="ts">
  import { nav } from '../lib/stores/nav.svelte';
  import { recorder } from '../lib/stores/recorder.svelte';
  import Button from '../lib/ui/Button.svelte';
  import Keys from '../lib/ui/Keys.svelte';
  import Select from '../lib/ui/Select.svelte';
  import TextField from '../lib/ui/TextField.svelte';

  let game = $state('all');
  let query = $state('');

  const hotkey = $derived(recorder.status?.hotkey.combo || 'Alt+F8');
  const seconds = $derived(recorder.status?.buffer.seconds ?? 30);
  const lengthText = $derived(seconds % 60 === 0 ? `${seconds / 60} minute${seconds === 60 ? '' : 's'}` : `${seconds} seconds`);

  const stateLine = $derived.by(() => {
    switch (recorder.view) {
      case 'buffering':
      case 'game':
        return 'The recorder is buffering.';
      case 'paused':
        return 'The recorder is paused.';
      case 'waiting':
        return 'The recorder is waiting for a game.';
      case 'starting':
        return 'The recorder is starting.';
      case 'error':
        return 'The recorder has stopped because of an error.';
      case 'nodaemon':
        return 'The recorder is not running.';
    }
  });
</script>

<section class="clips" aria-label="Clips">
  <div class="toolbar">
    <Select label="Game" options={[{ value: 'all', label: 'All games' }]} bind:value={game} />
    <div class="search">
      <TextField type="search" icon="search" label="Search clips" placeholder="Search clips" bind:value={query} />
    </div>
    <span class="spacer"></span>
    <span class="count small">0 clips</span>
    <Button disabled>Open folder</Button>
  </div>

  <div class="grid-area">
    <div class="empty">
      <h1 class="title">No clips yet</h1>
      <p class="body hint">Press <Keys combo={hotkey} /> to save the last {lengthText}.</p>
      <p class="small state">{stateLine}</p>
      <div><Button onclick={() => nav.go('settings')}>Open settings</Button></div>
    </div>
  </div>
</section>

<style>
  .clips {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }

  .toolbar {
    display: flex;
    align-items: center;
    gap: var(--s-12);
    height: var(--topbar-h);
    padding: 0 var(--s-24);
    border-bottom: var(--hairline) solid var(--line-1);
    flex: none;
  }

  .search {
    width: var(--toolbar-search-w);
  }

  .spacer {
    flex: 1;
  }

  .count {
    color: var(--fg-1);
  }

  .grid-area {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: var(--s-24);
  }

  .empty {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--s-8);
    width: var(--empty-w);
    margin-top: var(--s-24);
  }

  .hint {
    color: var(--fg-1);
  }

  .state {
    color: var(--fg-1);
    margin-bottom: var(--s-8);
  }
</style>
