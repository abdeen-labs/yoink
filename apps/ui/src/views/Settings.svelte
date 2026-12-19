<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The settings page (ui-spec 8, 8.1): a section index that stays put and follows the scroll,
  and the sections as cards in one scrolling column. No Save button: the store sends each change
  shortly after the last edit. Audio meters and Performance numbers are subscribed only while
  their section is on screen, and released when it leaves or the view closes.

  The search field heads the index (8.1): typing hides the rows, track blocks and sections that
  are not found (still mounted, so nothing loses its state), marks the found words, and
  announces the number of results. Ctrl+F focuses it, Escape clears it (and, when empty, goes
  back to the page), Enter or Down goes to the first found control.
-->
<script lang="ts">
  import { onDestroy, onMount, tick, untrack } from 'svelte';
  import '../styles/tokens-settings.css';
  import { backend } from '../lib/api';
  import type { DisplayInfo, SettingsInfo } from '../lib/api/types';
  import { highlightParts, resultsText } from '../lib/settings-search';
  import { nav } from '../lib/stores/nav.svelte';
  import { recorder } from '../lib/stores/recorder.svelte';
  import { settingsStore } from '../lib/stores/settings.svelte';
  import Buddy from '../lib/ui/Buddy.svelte';
  import Button from '../lib/ui/Button.svelte';
  import NoticeBar from '../lib/ui/NoticeBar.svelte';
  import TextField from '../lib/ui/TextField.svelte';
  import AboutSection from './settings/AboutSection.svelte';
  import AudioSection from './settings/AudioSection.svelte';
  import GeneralSection from './settings/GeneralSection.svelte';
  import HotkeySection from './settings/HotkeySection.svelte';
  import PerformanceSection from './settings/PerformanceSection.svelte';
  import RecordingSection from './settings/RecordingSection.svelte';
  import { SettingsSearch } from './settings/search.svelte';
  import SearchScopeProvider from './settings/SearchScopeProvider.svelte';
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

  const search = new SettingsSearch();
  const scopes = Object.fromEntries(SECTIONS.map((s) => [s.id, search.section(s.id, s.title)]));
  /** The sections that have something to show (all of them without a query). */
  const shownSections = $derived(SECTIONS.filter((s) => scopes[s.id]!.shown));
  const noResults = $derived(search.active && search.hits.length === 0);
  let searchEl: HTMLInputElement | undefined = $state();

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
    const list = shownSections;
    if (list.length === 0) return;
    let at = list[0]!.id;
    for (const s of list) {
      const el = content.querySelector<HTMLElement>(`#settings-${s.id}`);
      if (el && el.getBoundingClientRect().top <= top) at = s.id;
    }
    // At the very bottom the last section counts even when it is too short to reach the line.
    // A page that does not scroll (a short search result) keeps the first one.
    const scrolls = content.scrollHeight > content.clientHeight;
    if (scrolls && content.scrollTop + content.clientHeight >= content.scrollHeight - 1) at = list[list.length - 1]!.id;
    current = at;
  }

  function follow() {
    if (followRaf === 0) followRaf = requestAnimationFrame(followNow);
  }

  // Search: where the page lands when the search is cleared (a section to show, and whether its
  // heading takes focus), and the section of the row focused last while searching.
  let landing: { id: string; focus: boolean } | null = null;
  let focusedSection: string | null = null;
  let wasActive = false;

  // Another view asked for a section (the library's "Choose folder..." opens Storage). A search
  // is cleared first; the section is shown once every section is back.
  $effect(() => {
    const id = nav.section;
    if (id && content && SECTIONS.some((s) => s.id === id)) {
      nav.section = null;
      const filtering = untrack(() => search.active);
      search.query = '';
      if (filtering) landing = { id, focus: true };
      else show(id, true);
    }
  });

  // A query shows its results from the top. Clearing it brings every section back and lands at
  // the top of the section of the row focused last while searching, or at the top of the page.
  $effect(() => {
    const active = search.active;
    void search.terms;
    untrack(() => {
      if (active) {
        if (!wasActive) focusedSection = null;
        content?.scrollTo({ top: 0 });
        follow();
      } else if (wasActive) {
        const to = landing ?? (focusedSection ? { id: focusedSection, focus: false } : null);
        landing = null;
        focusedSection = null;
        void tick().then(() => {
          if (to) show(to.id, to.focus);
          else {
            content?.scrollTo({ top: 0 });
            current = SECTIONS[0]!.id;
          }
        });
      }
      wasActive = active;
    });
  });

  // Focus is never left on something the search just hid: it goes to the search field.
  $effect(() => {
    void search.terms;
    void tick().then(() => {
      const el = document.activeElement;
      if (el instanceof HTMLElement && content?.contains(el) && !el.checkVisibility()) searchEl?.focus();
    });
  });

  function onPageFocus(e: FocusEvent) {
    const el = e.target;
    if (!(el instanceof HTMLElement)) return;
    lastFocus = el;
    if (search.active && el.closest('.row')) focusedSection = el.closest<HTMLElement>('[data-section]')?.dataset.section ?? null;
  }

  /** The element focused last in the content, for Escape in an empty search field. */
  let lastFocus: HTMLElement | null = null;

  const FOCUSABLE = 'button, input, select, textarea, a[href], [tabindex]';

  /** The first control of a found row that can take focus, or else the first shown heading. */
  function firstTarget(): HTMLElement | null {
    if (!content) return null;
    for (const row of content.querySelectorAll<HTMLElement>('.row')) {
      if (!row.checkVisibility()) continue;
      for (const c of row.querySelectorAll<HTMLElement>(`.control :is(${FOCUSABLE})`)) {
        if (c.tabIndex >= 0 && !(c as HTMLButtonElement).disabled && c.checkVisibility()) return c;
      }
    }
    const first = shownSections[0];
    return first ? content.querySelector<HTMLElement>(`#settings-${first.id}-title`) : null;
  }

  function onSearchKey(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      if (search.query !== '') {
        search.query = '';
      } else {
        const back =
          lastFocus && lastFocus.isConnected && lastFocus.checkVisibility()
            ? lastFocus
            : content?.querySelector<HTMLElement>(`#settings-${current}-title`);
        back?.focus();
      }
    } else if ((e.key === 'Enter' || e.key === 'ArrowDown') && search.active && !noResults) {
      e.preventDefault();
      const to = firstTarget();
      to?.scrollIntoView({ block: 'nearest' });
      to?.focus({ preventScroll: true });
    }
  }

  function clearSearch() {
    search.query = '';
    searchEl?.focus();
  }

  // Ctrl+F finds a setting, as it finds a clip in the library. A key a control has taken (the
  // hotkey field while it captures a combination) is left alone.
  function onWindowKey(e: KeyboardEvent) {
    if (e.defaultPrevented) return;
    if (e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey && (e.key === 'f' || e.key === 'F')) {
      e.preventDefault();
      searchEl?.focus();
      searchEl?.select();
    }
  }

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

<svelte:window onkeydown={onWindowKey} />

{#snippet marked(text: string)}
  {#each highlightParts(text, search.terms) as part, i (i)}{#if part.hit}<mark class="hit">{part.text}</mark>{:else}{part.text}{/if}{/each}
{/snippet}

<section class="settings" aria-label="Settings">
  <div class="side">
    <div class="search" role="search">
      <TextField
        type="search"
        icon="search"
        label="Search settings"
        placeholder="Search settings"
        bind:value={search.query}
        bind:el={searchEl}
        onkeydown={onSearchKey}
      />
      {#if search.query !== ''}
        <span class="clear"><Button icon="close" compact variant="ghost" label="Clear search" onclick={clearSearch} /></span>
      {/if}
    </div>
    <p class="announce" aria-live="polite">{search.active ? resultsText(search.hits.length) : ''}</p>
    <nav class="index" aria-label="Settings sections">
      {#each SECTIONS as s (s.id)}
        <a
          class={current === s.id ? 'label' : 'body'}
          href="#settings-{s.id}"
          hidden={!scopes[s.id]!.shown}
          aria-current={current === s.id ? 'true' : undefined}
          onclick={(e) => {
            e.preventDefault();
            show(s.id, true);
          }}>{s.title}</a
        >
      {/each}
    </nav>
  </div>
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
    <div class="content" bind:this={content} onscroll={follow} onfocusin={onPageFocus}>
      {#if noResults}
        <div class="noresults">
          <Buddy pose="oops" size="var(--buddy-ml)" />
          <p class="body hint">No settings match “{search.query.trim()}”.</p>
          <div class="action"><Button variant="ghost" onclick={clearSearch}>Clear search</Button></div>
        </div>
      {/if}
      {#each SECTIONS as s (s.id)}
        <section
          class="card"
          id="settings-{s.id}"
          data-section={s.id}
          aria-labelledby="settings-{s.id}-title"
          hidden={!scopes[s.id]!.shown}
        >
          <div class="head">
            <h2 class="title-s" id="settings-{s.id}-title" tabindex="-1">{@render marked(s.title)}</h2>
            {#if s.note}<p class="small note">{s.note}</p>{/if}
          </div>
          <div class="rows">
            <SearchScopeProvider scope={scopes[s.id]!}>
              {#if s.id === 'recording'}
                <RecordingSection {displays} {refreshDisplays} />
              {:else if s.id === 'video'}
                <VideoSection {displays} />
              {:else if s.id === 'audio'}
                <AudioSection live={visible.audio === true && scopes.audio!.shown} />
              {:else if s.id === 'hotkey'}
                <HotkeySection />
              {:else if s.id === 'storage'}
                <StorageSection {info} />
              {:else if s.id === 'performance'}
                <PerformanceSection live={visible.performance === true && scopes.performance!.shown} />
              {:else if s.id === 'general'}
                <GeneralSection />
              {:else}
                <AboutSection {info} />
              {/if}
            </SearchScopeProvider>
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

  /* The index column: the search field, then 8 px under it the section entries (8.1). */
  .side {
    display: flex;
    flex-direction: column;
    gap: var(--set-search-gap);
    flex: none;
    width: var(--set-index-w);
    padding: var(--set-index-pad-y) var(--set-index-pad-x);
  }

  .search {
    position: relative;
    display: flex;
  }

  /* Room for the clear button at the field's right end. */
  .search :global(input) {
    padding-right: calc(var(--icon-btn-compact) + var(--s-4));
  }

  /* The compact round clear button, centered in the field's height at its right end. */
  .clear {
    position: absolute;
    top: calc((var(--h-control) - var(--icon-btn-compact)) / 2);
    right: calc((var(--h-control) - var(--icon-btn-compact)) / 2);
    display: flex;
  }

  /* The number of results, for screen readers only. */
  .announce {
    position: absolute;
    width: var(--hairline);
    height: var(--hairline);
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  .index {
    display: flex;
    flex-direction: column;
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

  .index a[hidden] {
    display: none;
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

  .card[hidden] {
    display: none;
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

  /* A found term (8.1), as in the rows: a lilac tint behind the text. */
  .hit {
    border-radius: var(--set-hit-r);
    background: var(--set-hit-bg);
    color: inherit;
  }

  /* No results (8.1, in the pattern of the library's, 5.4): a centered block over the cards'
     column, 48 px from its top. */
  .noresults {
    display: flex;
    flex-direction: column;
    align-items: center;
    flex: none;
    max-width: var(--set-content-max);
    padding-top: var(--set-noresults-top);
    text-align: center;
  }

  .noresults .hint {
    max-width: var(--set-noresults-w);
    margin-top: var(--set-noresults-gap-buddy);
    color: var(--fg-1);
    overflow-wrap: anywhere;
  }

  .noresults .action {
    margin-top: var(--set-noresults-gap-action);
  }
</style>
