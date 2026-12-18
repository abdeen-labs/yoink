<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The export panel's action area (ui-spec 7.1), pinned to the bottom: Export when idle; the
     stage, percentage, progress line and Cancel while running (with the "Stop this export?"
     popover); the result when done; the sentence, Details and Try again when failed. The only
     part of the panel that reads the progress. -->
<script lang="ts">
  import { tick } from 'svelte';
  import { fileNameOf, lastLines, percentText, stageText } from '../../lib/export-presets';
  import { formatBytes } from '../../lib/format';
  import { exportPanel } from '../../lib/stores/export.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import Icon from '../../lib/ui/Icon.svelte';
  import Popover from '../../lib/ui/Popover.svelte';

  const DETAIL_LINES = 12;

  let cancelEl: HTMLButtonElement | undefined = $state();
  let exportEl: HTMLButtonElement | undefined = $state();
  let doneEl: HTMLButtonElement | undefined = $state();
  let retryEl: HTMLButtonElement | undefined = $state();

  const phase = $derived(exportPanel.phase);
  const stage = $derived(exportPanel.stage);
  const percent = $derived(percentText(exportPanel.fraction));
  const details = $derived(exportPanel.failure?.details ? lastLines(exportPanel.failure.details, DETAIL_LINES) : '');
  /** The Details disclosure; closed again for every new failure. */
  let showDetails = $state(false);
  $effect(() => {
    void exportPanel.failure;
    showDetails = false;
  });

  // Focus follows the action area's state so keyboard users stay in place.
  let lastPhase = exportPanel.phase;
  $effect(() => {
    const p = phase;
    if (p === lastPhase) return;
    const hadFocus = document.activeElement?.closest('.export-actions') !== null || document.activeElement === document.body;
    lastPhase = p;
    if (!hadFocus) return;
    void tick().then(() => {
      if (p === 'running') cancelEl?.focus();
      else if (p === 'done') doneEl?.focus();
      else if (p === 'failed') retryEl?.focus();
      else exportEl?.focus();
    });
  });

  /** "Keep going" is focused when the popover opens (it is the second control). */
  let keepEl: HTMLButtonElement | undefined = $state();
  $effect(() => {
    if (exportPanel.confirmStop && keepEl) keepEl.focus({ preventScroll: true });
  });
</script>

<div class="export-actions">
  {#if phase === 'running'}
    <div class="running">
      <div class="status">
        <span class="stage body" aria-live="polite">{stage ? stageText(stage) : 'Starting'}</span>
        <span class="percent num">{percent}</span>
      </div>
      <div
        class="track"
        role="progressbar"
        aria-label="Export progress"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.floor(exportPanel.fraction * 100)}
      >
        <div class="fill" style:transform="scaleX({exportPanel.fraction})"></div>
      </div>
      <Button bind:el={cancelEl} large onclick={() => exportPanel.askStop()}>Cancel</Button>
      <Popover
        bind:open={exportPanel.confirmStop}
        anchor={cancelEl}
        placement="top"
        label="Stop this export?"
        autofocus={false}
      >
        <div class="confirm">
          <p class="question body">Stop this export?</p>
          <div class="buttons">
            <Button onclick={() => exportPanel.stop()}>Stop export</Button>
            <Button bind:el={keepEl} variant="primary" onclick={() => (exportPanel.confirmStop = false)}>Keep going</Button>
          </div>
        </div>
      </Popover>
    </div>
  {:else if phase === 'done' && exportPanel.done}
    {@const done = exportPanel.done}
    <div class="result" role="status">
      <div class="headline">
        <span class="ok"><Icon name="check" /></span>
        <span class="label">Saved {formatBytes(done.bytes, { precise: true })}</span>
      </div>
      <span class="file small" title={done.output}>{fileNameOf(done.output)}</span>
      {#if done.copied}
        <span class="small copy-ok">Copied to clipboard</span>
      {:else if done.copyError}
        <span class="small copy-warn" title={done.copyError}>Could not copy to the clipboard</span>
      {/if}
    </div>
    <div class="pair">
      <Button large onclick={() => void exportPanel.reveal()}>Show in folder</Button>
      <Button bind:el={doneEl} large onclick={() => exportPanel.dismiss()}>Done</Button>
    </div>
  {:else if phase === 'failed' && exportPanel.failure}
    {@const failure = exportPanel.failure}
    <div class="result" role="alert">
      <div class="headline">
        <span class="err"><Icon name="warning" /></span>
        <span class="body sentence">{failure.message}</span>
      </div>
      {#if details}
        <!-- A disclosure with the project's chevron, not the browser's triangle. A native
             button, so Enter and Space toggle it. -->
        <button
          type="button"
          class="disclosure small"
          aria-expanded={showDetails}
          aria-controls="export-details"
          onclick={() => (showDetails = !showDetails)}
        >
          <span class="chevron" class:open={showDetails}><Icon name="chevron-down" /></span>
          Details
        </button>
        {#if showDetails}
          <pre class="log num-s" id="export-details" tabindex="-1">{details}</pre>
        {/if}
      {/if}
    </div>
    <Button bind:el={retryEl} large onclick={() => void exportPanel.start()} disabled={!exportPanel.canExport}>Try again</Button>
  {:else}
    <Button bind:el={exportEl} variant="primary" large disabled={!exportPanel.canExport} onclick={() => void exportPanel.start()}>
      Export
    </Button>
  {/if}
</div>

<style>
  .export-actions {
    display: flex;
    flex-direction: column;
    gap: var(--s-12);
    padding: var(--s-16);
    border-top: var(--hairline) solid var(--line-1);
    background: var(--bg-1);
    flex: none;
  }

  /* Full-width buttons. */
  .export-actions :global(.btn) {
    width: 100%;
  }

  .running {
    display: flex;
    flex-direction: column;
    gap: var(--s-8);
  }

  .status {
    display: flex;
    align-items: baseline;
    gap: var(--s-8);
  }

  .stage {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .percent {
    flex: none;
  }

  .track {
    height: var(--export-progress-h);
    margin-bottom: var(--s-4);
    background: var(--bg-4);
    overflow: hidden;
  }

  .fill {
    height: 100%;
    background: var(--fg-0);
    transform-origin: left;
  }

  .confirm {
    display: flex;
    flex-direction: column;
    gap: var(--s-12);
    padding: var(--s-8);
  }

  .question {
    margin: 0;
  }

  .buttons {
    display: flex;
    gap: var(--s-8);
  }

  .buttons :global(.btn) {
    width: auto;
  }

  .result {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    min-width: 0;
  }

  .headline {
    display: flex;
    align-items: flex-start;
    gap: var(--s-8);
  }

  .ok,
  .err {
    display: inline-flex;
    flex: none;
  }

  .ok {
    color: var(--ok);
  }

  .err {
    color: var(--err);
  }

  .sentence {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .file {
    color: var(--fg-1);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .copy-ok {
    color: var(--fg-1);
  }

  .copy-warn {
    color: var(--warn);
  }

  .pair {
    display: flex;
    gap: var(--s-8);
  }

  .pair :global(.btn) {
    flex: 1;
    width: auto;
  }

  /* A text disclosure: `small` in --fg-1, the chevron points right when closed, down when open. */
  .disclosure {
    display: inline-flex;
    align-items: center;
    gap: var(--s-4);
    width: fit-content;
    padding: 0;
    border: none;
    border-radius: var(--r-1);
    background: none;
    color: var(--fg-1);
    font-family: var(--font-ui);
    cursor: pointer;
    transition: color var(--t-fast) var(--ease);
  }

  .disclosure:hover {
    color: var(--fg-0);
  }

  .chevron {
    display: inline-flex;
    transform: rotate(-90deg);
    transition: transform var(--t-fast) var(--ease);
  }

  .chevron.open {
    transform: none;
  }

  .log {
    max-height: var(--export-details-max-h);
    margin: var(--s-8) 0 0;
    padding: var(--s-8);
    overflow: auto;
    border: var(--hairline) solid var(--line-1);
    border-radius: var(--r-1);
    background: var(--bg-0);
    color: var(--fg-1);
    white-space: pre;
    user-select: text;
  }
</style>
