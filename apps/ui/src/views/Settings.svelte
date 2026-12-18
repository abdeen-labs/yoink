<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The settings page (ui-spec 8, 8.1): a section index that stays put and follows the scroll,
  and the sections in one scrolling column. No Save button: the store sends each change shortly
  after the last edit. Audio meters and Performance numbers are subscribed only while their
  section is on screen, and released when it leaves or the view closes.
-->
<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { backend } from '../lib/api';
  import type { DisplayInfo, SettingsInfo } from '../lib/api/types';
  import { nav } from '../lib/stores/nav.svelte';
  import { recorder } from '../lib/stores/recorder.svelte';
  import { settingsStore } from '../lib/stores/settings.svelte';
  import NoticeBar from '../lib/ui/NoticeBar.svelte';
  import AboutSection from './settings/AboutSection.svelte';
  import AudioSection from './settings/AudioSection.svelte';
  import GeneralSection from './settings/GeneralSection.svelte';
  import HotkeySection from './settings/HotkeySection.svelte';
  import PerformanceSection from './settings/PerformanceSection.svelte';
  import RecordingSection from './settings/RecordingSection.svelte';
  import StorageSection from './settings/StorageSection.svelte';
  import VideoSection from './settings/VideoSection.svelte';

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
  type SectionId = (typeof SECTIONS)[number]['id'];

  let current: SectionId = $state(SECTIONS[0].id);
  let starting = $state(false);
  let content: HTMLDivElement | undefined = $state();
  /** Sections at least partly on screen. */
  let visible: Record<string, boolean> = $state({});

  // Listings shared by sections, read when the page opens (never polled).
  let displays: DisplayInfo[] = $state([]);
  let info: SettingsInfo | null = $state(null);

  function refreshDisplays() {
    if (!recorder.connection.connected) return;
    backend.request('displays.list').then(
      (list) => (displays = list),
      () => {},
    );
  }

  function show(id: string, focus: boolean) {
    const el = content?.querySelector<HTMLElement>(`#settings-${id}`);
    if (!el || !content) return;
    current = id as SectionId;
    content.scrollTo({ top: el.offsetTop - content.offsetTop - parseFloat(getComputedStyle(content).paddingTop) });
    if (focus) el.querySelector<HTMLElement>('h2')?.focus({ preventScroll: true });
  }

  /** The current section: the last one whose heading is at or above a line near the top. */
  function follow() {
    if (!content) return;
    const top = content.getBoundingClientRect().top + content.clientHeight / 4;
    let at: SectionId = SECTIONS[0].id;
    for (const s of SECTIONS) {
      const el = content.querySelector<HTMLElement>(`#settings-${s.id}`);
      if (el && el.getBoundingClientRect().top <= top) at = s.id;
    }
    // At the very bottom the last section counts even when it is too short to reach the line.
    if (content.scrollTop + content.clientHeight >= content.scrollHeight - 1) at = SECTIONS[SECTIONS.length - 1]!.id;
    current = at;
  }

  // Another view asked for a section (the library's "Choose folder..." opens Storage).
  $effect(() => {
    const id = nav.section;
    if (id && content && SECTIONS.some((s) => s.id === id)) {
      show(id, true);
      nav.section = null;
    }
  });

  // Which sections are on screen, for the meters and stats subscriptions.
  $effect(() => {
    if (!content) return;
    const root = content;
    const io = new IntersectionObserver(
      (entries) => {
        for (const e of entries) visible[(e.target as HTMLElement).dataset.section ?? ''] = e.isIntersecting;
      },
      { root },
    );
    for (const el of root.querySelectorAll<HTMLElement>('[data-section]')) io.observe(el);
    return () => io.disconnect();
  });

  // The recorder coming back (or starting) re-reads the listings.
  $effect(() => {
    if (recorder.connection.connected) refreshDisplays();
  });

  onMount(() => {
    settingsStore.open();
    backend.settingsInfo().then(
      (i) => (info = i),
      () => {},
    );
  });

  onDestroy(() => settingsStore.close());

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
  {:else if settingsStore.loadError}
    <NoticeBar message="The settings could not be read: {settingsStore.loadError}" />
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
            show(s.id, true);
          }}>{s.title}</a
        >
      {/each}
    </nav>
    <div class="content" bind:this={content} onscroll={follow}>
      {#each SECTIONS as s (s.id)}
        <section class="group" id="settings-{s.id}" data-section={s.id} aria-labelledby="settings-{s.id}-title">
          <h2 class="title-s" id="settings-{s.id}-title" tabindex="-1">{s.title}</h2>
          {#if s.id === 'recording'}
            <RecordingSection {displays} {refreshDisplays} />
          {:else if s.id === 'video'}
            <VideoSection {displays} />
          {:else if s.id === 'audio'}
            <AudioSection live={visible.audio === true} />
          {:else if s.id === 'hotkey'}
            <HotkeySection />
          {:else if s.id === 'storage'}
            <StorageSection {info} />
          {:else if s.id === 'performance'}
            <PerformanceSection live={visible.performance === true} />
          {:else if s.id === 'general'}
            <GeneralSection />
          {:else}
            <AboutSection {info} />
          {/if}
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
    overflow-x: hidden;
    overflow-y: auto;
    padding: var(--s-24) var(--s-32);
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: var(--s-16);
    max-width: var(--settings-content-max);
  }

  .group + .group {
    margin-top: var(--s-32);
    padding-top: var(--s-32);
    border-top: var(--hairline) solid var(--line-1);
  }

  .group h2 {
    color: var(--fg-0);
  }
</style>
