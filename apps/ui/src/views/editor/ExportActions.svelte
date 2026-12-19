<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The export panel's action area (ui-spec 7, 7.1), pinned to the bottom: Export when idle; the
     stage, percentage, progress bar with a sparkle riding on it, and Cancel while running (with
     the "Stop this export?" popover); the buddy, the confetti (once) and the result when done;
     the buddy, the sentence, Details and Try again when failed. The only part of the panel that
     reads the progress. -->
<script lang="ts">
  import { tick } from 'svelte';
  import { fileNameOf, lastLines, percentText, stageText } from '../../lib/export-presets';
  import { formatBytes } from '../../lib/format';
  import { exportPanel } from '../../lib/stores/export.svelte';
  import Buddy from '../../lib/ui/Buddy.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import Confetti from '../../lib/ui/Confetti.svelte';
  import Icon from '../../lib/ui/Icon.svelte';
  import { SPARK_PATH } from '../../lib/ui/Spark.svelte';
  import Popover from '../../lib/ui/Popover.svelte';

  const DETAIL_LINES = 12;

  let cancelEl: HTMLButtonElement | undefined = $state();
  let exportEl: HTMLButtonElement | undefined = $state();
  let doneEl: HTMLButtonElement | undefined = $state();
  let retryEl: HTMLButtonElement | undefined = $state();

  const phase = $derived(exportPanel.phase);
  const stage = $derived(exportPanel.stage);
  const percent = $derived(percentText(exportPanel.fraction));
  const fillWidth = $derived(`${Math.min(1, Math.max(0, exportPanel.fraction)) * 100}%`);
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
        class="bar"
        role="progressbar"
        aria-label="Export progress"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.floor(exportPanel.fraction * 100)}
      >
        <div class="fill" style:width={fillWidth}>
          <!-- A sparkle riding on the leading end of the fill, outlined in the card's color. -->
          <svg class="rider" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
            <path class="outline" d={SPARK_PATH} />
            <path class="spark" d={SPARK_PATH} />
          </svg>
        </div>
      </div>
    </div>
    <Button bind:el={cancelEl} large onclick={() => exportPanel.askStop()}>Cancel</Button>
    <Popover bind:open={exportPanel.confirmStop} anchor={cancelEl} placement="top" label="Stop this export?" autofocus={false}>
      <div class="confirm">
        <p class="question body">Stop this export?</p>
        <div class="buttons">
          <Button onclick={() => exportPanel.stop()}>Stop export</Button>
          <Button bind:el={keepEl} variant="primary" onclick={() => (exportPanel.confirmStop = false)}>Keep going</Button>
        </div>
      </div>
    </Popover>
  {:else if phase === 'done' && exportPanel.done}
    {@const done = exportPanel.done}
    <div class="result" role="status">
      <span class="buddy">
        <Buddy pose="yay" size="var(--buddy-m)" />
        <span class="burst"><Confetti auto /></span>
      </span>
      <div class="text">
        <span class="label">Saved <span class="bytes">{formatBytes(done.bytes, { precise: true })}</span></span>
        <span class="file small" title={done.output}>{fileNameOf(done.output)}</span>
        {#if done.copied}
          <span class="small copy-ok">Copied to clipboard</span>
        {:else if done.copyError}
          <span class="small copy-warn" title={done.copyError}>Could not copy to the clipboard</span>
        {/if}
      </div>
    </div>
    <div class="pair">
      <Button large onclick={() => void exportPanel.reveal()}>Show in folder</Button>
      <Button bind:el={doneEl} large onclick={() => exportPanel.dismiss()}>Done</Button>
    </div>
  {:else if phase === 'failed' && exportPanel.failure}
    {@const failure = exportPanel.failure}
    <div class="failed" role="alert">
      <div class="result">
        <span class="buddy"><Buddy pose="oops" size="var(--buddy-s)" /></span>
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
          <pre class="log mono-s" id="export-details" tabindex="-1">{details}</pre>
        {/if}
      {/if}
    </div>
    <Button bind:el={retryEl} large onclick={() => void exportPanel.start()} disabled={!exportPanel.canExport}>Try again</Button>
  {:else}
    <Button bind:el={exportEl} variant="primary" large icon="sparkle" disabled={!exportPanel.canExport} onclick={() => void exportPanel.start()}>
      Export
    </Button>
  {/if}
</div>

<style>
  /* Pinned to the bottom: a hairline above, padding 16, 12 between its parts. */
  .export-actions {
    display: flex;
    flex-direction: column;
    gap: var(--export-action-gap);
    padding: var(--export-pad);
    border-top: var(--hairline) solid var(--line-1);
    flex: none;
  }

  /* Full-width buttons. */
  .export-actions > :global(.btn) {
    width: 100%;
  }

  .running {
    display: flex;
    flex-direction: column;
    gap: var(--export-bar-gap);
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
    font-weight: var(--fw-bold);
  }

  /* A 10 px pill, --bg-4, filled in --accent; the width follows with a 200 ms linear
     transition. */
  .bar {
    height: var(--export-bar-h);
    border-radius: var(--r-pill);
    background: var(--bg-4);
  }

  .fill {
    position: relative;
    height: 100%;
    border-radius: var(--r-pill);
    background: var(--accent);
    transition: width var(--export-bar-t) linear;
  }

  /* The sparkle at 18 px, centered on the fill's leading end, with a 2 px --bg-1 outline. */
  .rider {
    position: absolute;
    top: 50%;
    right: 0;
    width: var(--progress-mark);
    height: var(--progress-mark);
    overflow: visible;
    transform: translate(50%, -50%);
  }

  .rider path {
    stroke-linejoin: round;
    vector-effect: non-scaling-stroke;
  }

  .outline {
    fill: var(--bg-1);
    stroke: var(--bg-1);
    stroke-width: calc(var(--export-mark-stroke) + 2 * var(--export-mark-outline));
  }

  .spark {
    fill: var(--accent);
    stroke: var(--accent);
    stroke-width: var(--export-mark-stroke);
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

  /* The buddy at the left, the text beside it. */
  .result {
    display: flex;
    align-items: center;
    gap: var(--s-12);
    min-width: 0;
  }

  .buddy {
    position: relative;
    display: flex;
    flex: none;
  }

  /* The confetti flies from the buddy's middle. */
  .burst {
    position: absolute;
    left: 50%;
    top: 50%;
    display: flex;
  }

  .text {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .bytes {
    font-variant-numeric: tabular-nums;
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
  }

  .failed {
    display: flex;
    flex-direction: column;
    gap: var(--s-8);
    min-width: 0;
  }

  .sentence {
    min-width: 0;
    overflow-wrap: anywhere;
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

  /* The last FFmpeg lines: the only monospaced text in the app. */
  .log {
    max-height: var(--export-log-max-h);
    margin: 0;
    padding: var(--s-8);
    overflow: auto;
    border-radius: var(--r-1);
    background: var(--bg-0);
    color: var(--fg-1);
    white-space: pre;
    user-select: text;
  }
</style>
