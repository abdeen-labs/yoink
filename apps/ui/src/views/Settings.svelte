<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The settings page (ui-spec 8). For now: the page frame (section index and content column),
  the no-daemon notice and the section headings. The settings task fills in the rows.
-->
<script lang="ts">
  import { backend } from '../lib/api';
  import { nav } from '../lib/stores/nav.svelte';
  import { recorder } from '../lib/stores/recorder.svelte';
  import NoticeBar from '../lib/ui/NoticeBar.svelte';

  const SECTIONS = [
    { id: 'recording', title: 'Recording' },
    { id: 'video', title: 'Video' },
    { id: 'audio', title: 'Audio' },
    { id: 'hotkey', title: 'Hotkey' },
    { id: 'storage', title: 'Storage' },
    { id: 'performance', title: 'Performance' },
    { id: 'general', title: 'General' },
    { id: 'about', title: 'About' },
  ] as const;

  let current: string = $state(SECTIONS[0].id);
  let starting = $state(false);
  let content: HTMLDivElement | undefined = $state();

  function show(id: string) {
    current = id;
    content?.querySelector(`#settings-${id}`)?.scrollIntoView({ block: 'start' });
  }

  // Another view asked for a section (the library's "Choose folder..." opens Storage).
  $effect(() => {
    const id = nav.section;
    if (id && content && SECTIONS.some((s) => s.id === id)) {
      show(id);
      nav.section = null;
    }
  });

  async function start() {
    starting = true;
    try {
      await backend.startDaemon();
    } catch (e) {
      console.warn('daemon_start failed', e);
    } finally {
      starting = false;
    }
  }
</script>

<section class="settings" aria-label="Settings">
  {#if recorder.known && !recorder.connection.connected}
    <NoticeBar
      message="The recorder is not running, so settings cannot be changed."
      action="Start recorder"
      actionDisabled={starting}
      onaction={start}
    />
  {/if}
  <div class="columns">
    <nav class="index" aria-label="Settings sections">
      {#each SECTIONS as s (s.id)}
        <a
          class="body"
          href="#settings-{s.id}"
          aria-current={current === s.id ? 'true' : undefined}
          onclick={(e) => {
            e.preventDefault();
            show(s.id);
          }}>{s.title}</a
        >
      {/each}
    </nav>
    <div class="content" bind:this={content}>
      <h1 class="title">Settings</h1>
      {#each SECTIONS as s (s.id)}
        <section class="group" id="settings-{s.id}" aria-labelledby="settings-{s.id}-title">
          <h2 class="title-s" id="settings-{s.id}-title">{s.title}</h2>
          <p class="small pending">Not built yet.</p>
        </section>
      {/each}
    </div>
  </div>
</section>

<style>
  .settings {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }

  .columns {
    display: flex;
    flex: 1;
    min-height: 0;
  }

  .index {
    display: flex;
    flex-direction: column;
    width: var(--settings-index-w);
    padding: var(--s-24) var(--s-16);
    flex: none;
  }

  .index a {
    display: flex;
    align-items: center;
    min-height: var(--control-h);
    color: var(--fg-1);
    text-decoration: none;
    border-radius: var(--r-1);
    transition: color var(--t-fast) var(--ease);
  }

  .index a:hover,
  .index a[aria-current='true'] {
    color: var(--fg-0);
  }

  .content {
    flex: 1;
    min-width: 0;
    overflow: auto;
    padding: var(--s-24) var(--s-32);
  }

  .content > :global(*) {
    max-width: var(--settings-content-max);
  }

  .title {
    margin-bottom: var(--s-24);
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: var(--s-16);
  }

  .group + .group {
    margin-top: var(--s-32);
    padding-top: var(--s-32);
    border-top: var(--hairline) solid var(--line-1);
  }

  .pending {
    color: var(--fg-1);
  }
</style>
