<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The window shell: top bar and the current view (ui-spec 4). -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { backend } from './lib/api';
  import { nav } from './lib/stores/nav.svelte';
  import { recorder } from './lib/stores/recorder.svelte';
  import Button from './lib/ui/Button.svelte';
  import Tooltip from './lib/ui/Tooltip.svelte';
  import TopBar from './shell/TopBar.svelte';
  import Clips from './views/Clips.svelte';
  import Settings from './views/Settings.svelte';

  // Development builds only: the component gallery at #gallery. The import disappears from
  // production builds because the condition is a build-time constant.
  const loadGallery = import.meta.env.DEV ? () => import('./views/Gallery.svelte') : null;
  let hash = $state(window.location.hash);
  const showGallery = $derived(loadGallery !== null && hash === '#gallery');

  onMount(() => {
    recorder.start();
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
    <main class="view">
      {#if nav.view === 'settings'}
        <Settings />
      {:else if nav.view === 'editor'}
        <!-- The editor arrives with its own task; until then a frame that leads back. -->
        <section class="editor-pending" aria-label="Editor">
          <div><Button variant="ghost" icon="chevron-left" onclick={() => nav.go('clips')}>Clips</Button></div>
          <p class="body pending">The editor is not built yet.</p>
          <p class="small path selectable">{nav.clip}</p>
        </section>
      {:else}
        <Clips />
      {/if}
    </main>
  </div>
{/if}

<Tooltip />

<style>
  .shell {
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  .view {
    flex: 1;
    min-height: 0;
  }

  .editor-pending {
    display: flex;
    flex-direction: column;
    gap: var(--s-8);
    padding: var(--s-8) var(--s-16);
  }

  .pending,
  .path {
    color: var(--fg-1);
  }
</style>
