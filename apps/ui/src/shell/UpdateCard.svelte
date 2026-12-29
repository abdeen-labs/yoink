<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The update card (ui-spec 4.3), inside the popover of the top bar's Update pill and of Settings,
  About's `Update…`: the new version, its release notes, and what can be done about it. An
  installed copy updates in place; a portable copy is sent to the download page.
-->
<script lang="ts">
  import type { UpdateStatus } from '../lib/api/types';
  import { updates } from '../lib/stores/update.svelte';
  import { progressFraction, progressLine } from '../lib/update-format';
  import Button from '../lib/ui/Button.svelte';
  import Notes from '../lib/ui/Notes.svelte';

  interface Props {
    /** Overrides for the gallery; the live update state otherwise. */
    status?: UpdateStatus | null | undefined;
    refused?: string | null | undefined;
    /** Gallery only: the buttons do nothing. */
    demo?: boolean;
    /** Later: closes the popover. */
    onlater?: () => void;
  }

  let { status, refused, demo = false, onlater }: Props = $props();

  const s = $derived(status === undefined ? updates.status : status);
  const refusal = $derived(refused === undefined ? updates.refused : refused);
  const available = $derived(s?.available ?? null);
  const phase = $derived(s?.phase ?? 'idle');
  const portable = $derived(s?.channel === 'portable');
  const working = $derived(phase !== 'idle');
  /** The newest failure: a refused action, else the status's error. */
  const problem = $derived(refusal ?? s?.error ?? null);
  const fraction = $derived(progressFraction(s?.progress ?? null));

  const uid = $props.id();
  const headingId = `update-card-${uid}`;

  function act(action: () => Promise<void>): void {
    if (demo) return;
    void action();
  }
</script>

<div class="card" role="group" aria-labelledby={headingId}>
  <section class="head">
    <h2 class="title-s" id={headingId}>
      {available ? `Yoink ${available.version} available` : 'Yoink is up to date'}
    </h2>
    {#if s}<p class="small quiet">Current version: {s.current}</p>{/if}
  </section>

  {#if available}
    <!-- Scrolls when the notes are long; Chromium makes a scrolling region keyboard-focusable. -->
    <section class="notes" aria-label="What's new in {available.version}">
      <Notes body={available.notes} empty="No release notes for this version." />
    </section>

    <section class="footer">
      {#if phase === 'downloading'}
        <p class="body" aria-live="polite">{progressLine(s?.progress ?? null)}</p>
        {#if fraction !== null}
          <div
            class="bar"
            role="progressbar"
            aria-label="Download progress"
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.floor(fraction * 100)}
          >
            <div class="fill" style:width="{fraction * 100}%"></div>
          </div>
        {/if}
      {:else if phase === 'installing'}
        <p class="body" aria-live="polite">Installing… Yoink will restart shortly.</p>
      {:else if phase === 'checking'}
        <p class="body" aria-live="polite">Checking…</p>
      {/if}
      {#if problem && !working}
        <p class="body problem" role="alert">{problem}</p>
      {/if}
      <div class="buttons">
        {#if portable}
          <Button variant="primary" disabled={working} onclick={() => act(() => updates.openDownloadPage())}>
            Open download page
          </Button>
        {:else}
          <Button variant="primary" disabled={working} onclick={() => act(() => updates.install())}>
            {s?.error ? 'Try again' : 'Update now'}
          </Button>
        {/if}
        <Button variant="ghost" disabled={phase === 'installing'} onclick={() => onlater?.()}>Later</Button>
      </div>
      <p class="small quiet">
        {portable
          ? 'Portable build: download the new zip and replace this folder.'
          : 'Yoink will close, update, and reopen automatically. Your settings and clips are preserved.'}
      </p>
    </section>
  {/if}
</div>

<style>
  .card {
    display: flex;
    flex-direction: column;
    width: calc(var(--update-popover-w) - 2 * var(--s-8) - 2 * var(--hairline));
  }

  section {
    padding: var(--s-8);
  }

  section + section {
    border-top: var(--hairline) solid var(--line-1);
  }

  .head {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }

  h2,
  p {
    margin: 0;
  }

  h2 {
    color: var(--fg-0);
  }

  .quiet {
    color: var(--fg-1);
  }

  .notes {
    max-height: var(--update-notes-max-h);
    overflow-y: auto;
  }

  .footer {
    display: flex;
    flex-direction: column;
    gap: var(--s-8);
  }

  .problem {
    color: var(--err);
  }

  .buttons {
    display: flex;
    gap: var(--s-8);
  }

  /* As the export bar (7): a pill on --bg-4, filled in --accent. */
  .bar {
    height: var(--update-bar-h);
    border-radius: var(--r-pill);
    background: var(--bg-4);
  }

  .fill {
    height: 100%;
    border-radius: var(--r-pill);
    background: var(--accent);
    transition: width var(--t-fast) linear;
  }
</style>
