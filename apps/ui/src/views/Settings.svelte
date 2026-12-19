<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The settings page (ui-spec 8, 8.1): a section index that stays put and follows the scroll,
  and the sections as cards in one scrolling column. No Save button: the store sends each change
  shortly after the last edit. Audio meters and Performance numbers are subscribed only while
  their section is on screen, and released when it leaves or the view closes.
-->
<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import '../styles/tokens-settings.css';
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

  const SECTIONS: readonly { id: string; title: string; note?: string }[] = [
    { id: 'recording', title: 'Recording' },
    { id: 'video', title: 'Video', note: 'Changing video settings restarts the recording.' },
    { id: 'audio', title: 'Audio', note: 'Using Wave Link, Sonar or Voicemeeter? Set Game and Comms to its outputs.' },
    { id: 'hotkey', title: 'Hotkey' },
    { id: 'storage', title: 'Storage' },
    { id: 'performance', title: 'Performance' },
    { id: 'general', title: 'General' },
    { id: 'about', title: 'About' },
  ];

  let current: string = $state(SECTIONS[0]!.id);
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
    current = id;
    const top = el.getBoundingClientRect().top - content.getBoundingClientRect().top + content.scrollTop;
    content.scrollTo({ top: top - parseFloat(getComputedStyle(content).paddingTop) });
    if (focus) el.querySelector<HTMLElement>('h2')?.focus({ preventScroll: true });
  }

  /** The current section: the last one whose card is at or above a line near the top.
   *  Coalesced to one layout read per animation frame while scrolling. */
  let followRaf = 0;
  function followNow() {
    followRaf = 0;
    if (!content) return;
    const top = content.getBoundingClientRect().top + content.clientHeight / 4;
    let at = SECTIONS[0]!.id;
    for (const s of SECTIONS) {
      const el = content.querySelector<HTMLElement>(`#settings-${s.id}`);
      if (el && el.getBoundingClientRect().top <= top) at = s.id;
    }
    // At the very bottom the last section counts even when it is too short to reach the line.
    if (content.scrollTop + content.clientHeight >= content.scrollHeight - 1) at = SECTIONS[SECTIONS.length - 1]!.id;
    current = at;
  }

  function follow() {
    if (followRaf === 0) followRaf = requestAnimationFrame(followNow);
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

  onDestroy(() => {
    if (followRaf !== 0) cancelAnimationFrame(followRaf);
    settingsStore.close();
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
  <nav class="index" aria-label="Settings sections">
    {#each SECTIONS as s (s.id)}
      <a
        class={current === s.id ? 'label' : 'body'}
        href="#settings-{s.id}"
        aria-current={current === s.id ? 'true' : undefined}
        onclick={(e) => {
          e.preventDefault();
          show(s.id, true);
        }}>{s.title}</a
      >
    {/each}
  </nav>
  <div class="main">
    {#if recorder.known && !recorder.connection.connected}
      <div class="notice">
        <NoticeBar
          message="The recorder is not running, so settings cannot be changed."
          action="Start recorder"
          actionDisabled={starting}
          onaction={start}
        />
      </div>
    {:else if settingsStore.loadError}
      <div class="notice">
        <NoticeBar message="The settings could not be read: {settingsStore.loadError}" />
      </div>
    {/if}
    <div class="content" bind:this={content} onscroll={follow}>
      {#each SECTIONS as s (s.id)}
        <section class="card" id="settings-{s.id}" data-section={s.id} aria-labelledby="settings-{s.id}-title">
          <div class="head">
            <h2 class="title-s" id="settings-{s.id}-title" tabindex="-1">{s.title}</h2>
            {#if s.note}<p class="small note">{s.note}</p>{/if}
          </div>
          <div class="rows">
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
          </div>
        </section>
      {/each}
    </div>
  </div>
</section>

<style>
  /* ui-spec 8: the index stays put at the left; the content scrolls on --bg-0 beside it. */
  .settings {
    display: flex;
    height: 100%;
    min-height: 0;
    background: var(--bg-0);
  }

  .index {
    display: flex;
    flex-direction: column;
    flex: none;
    width: var(--set-index-w);
    padding: var(--set-index-pad-y) var(--set-index-pad-x);
  }

  .index a {
    display: flex;
    align-items: center;
    flex: none;
    height: var(--set-index-entry-h);
    padding: 0 var(--set-index-entry-pad);
    border-radius: var(--r-pill);
    color: var(--fg-1);
    text-decoration: none;
    white-space: nowrap;
    transition:
      color var(--t-fast) var(--ease),
      background-color var(--t-fast) var(--ease);
  }

  .index a:hover,
  .index a[aria-current='true'] {
    color: var(--fg-0);
  }

  .index a[aria-current='true'] {
    background: var(--bg-2);
  }

  .main {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
    min-height: 0;
  }

  /* The notice banner sits inside the content's side padding, above the cards, and stays in
     view while they scroll. */
  .notice {
    flex: none;
    max-width: calc(var(--set-content-max) + 2 * var(--set-content-pad-x));
    padding: var(--set-content-pad-top) var(--set-content-pad-x) 0;
  }

  .content {
    display: flex;
    flex-direction: column;
    gap: var(--set-card-gap);
    flex: 1;
    min-height: 0;
    overflow-x: hidden;
    overflow-y: auto;
    padding: var(--set-content-pad-top) var(--set-content-pad-x) var(--set-content-pad-bottom);
  }

  .card {
    display: flex;
    flex-direction: column;
    gap: var(--set-head-to-rows);
    flex: none;
    max-width: var(--set-content-max);
    padding: var(--set-card-pad-y) var(--set-card-pad-x);
    border-radius: var(--r-3);
    background: var(--bg-1);
  }

  .head {
    display: flex;
    flex-direction: column;
    gap: var(--set-head-gap);
  }

  .head h2 {
    align-self: flex-start;
    color: var(--fg-0);
  }

  /* The index moves focus to the heading: its ring is rounded like everything else. */
  .head h2:focus-visible {
    border-radius: var(--r-1);
  }

  .note {
    color: var(--fg-1);
  }

  .rows {
    display: flex;
    flex-direction: column;
    gap: var(--set-row-gap);
    min-width: 0;
  }
</style>
