<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The window shell: top bar and the current view (ui-spec 4). -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { backend } from './lib/api';
  import { desktopInput } from './lib/desktop-input';
  import { nav } from './lib/stores/nav.svelte';
  import { recorder } from './lib/stores/recorder.svelte';
  import { updates } from './lib/stores/update.svelte';
  import Button from './lib/ui/Button.svelte';
  import NoticeBar from './lib/ui/NoticeBar.svelte';
  import Tooltip from './lib/ui/Tooltip.svelte';
  import Cards from './shell/Cards.svelte';
  import TopBar from './shell/TopBar.svelte';
  import Clips from './views/Clips.svelte';
  import Editor from './views/Editor.svelte';
  import Settings from './views/Settings.svelte';

  // Development builds only: the component gallery at #gallery. The import disappears from
  // production builds because the condition is a build-time constant.
  const loadGallery = import.meta.env.DEV ? () => import('./views/Gallery.svelte') : null;
  let hash = $state(window.location.hash);
  const showGallery = $derived(loadGallery !== null && hash === '#gallery');

  onMount(desktopInput);

  onMount(() => {
    recorder.start();
    updates.start();
    let launchSeen = false;
    const offLaunch = backend.on('launch', (args) => {
      launchSeen = true;
      nav.apply(args);
    });
    backend.launchArgs().then(
      (args) => {
        if (!launchSeen) nav.apply(args);
      },
      (e: unknown) => console.warn('launch_args failed', e),
    );
    const onHash = () => (hash = window.location.hash);
    window.addEventListener('hashchange', onHash);
    return () => {
      offLaunch();
      window.removeEventListener('hashchange', onHash);
    };
  });

  function onkeydown(e: KeyboardEvent) {
    if (!e.ctrlKey || e.altKey || e.shiftKey || e.metaKey) return;
    if (e.key === '1') {
      e.preventDefault();
      nav.go('clips');
    } else if (e.key === '2') {
      e.preventDefault();
      nav.go('settings');
    }
  }
</script>

<svelte:window {onkeydown} />

{#if showGallery && loadGallery}
  {#await loadGallery() then gallery}
    <gallery.default />
  {/await}
{:else}
  <div class="shell">
    <TopBar />
    {#if updates.updatedTo}
      <!-- Once after an update (4.3): what changed is one click away. -->
      <div class="after-update">
        <NoticeBar
          tone="ok"
          message="Yoink was updated to {updates.updatedTo}"
          action="What's new"
          onaction={() => updates.openWhatsNew()}
          ondismiss={() => updates.dismissUpdated()}
        />
      </div>
    {/if}
    <main class="view">
      {#if nav.view === 'settings'}
        <Settings />
      {:else if nav.view === 'editor'}
        <Editor />
      {:else}
        <Clips />
      {/if}
    </main>
  </div>
{/if}

<Cards />
<Tooltip />

<style>
  .shell {
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  /* Under the top bar, inside the same side padding as the bar's left part. */
  .after-update {
    flex: none;
    padding: 0 var(--s-16) var(--s-8);
  }

  .view {
    flex: 1;
    min-height: 0;
  }
</style>
