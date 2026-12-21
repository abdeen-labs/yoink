<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The selection bar of the library (ui-spec 5.5): a pill floating at the bottom of the grid.
  With several clips selected it says how many and how large they are, and holds what can be
  done to all of them: Select all, Export…, Copy, Show in folder and Delete, and a round Clear.
  While clips are exported it shows which one, the progress bar and Stop; afterwards what was
  saved, with Show in folder and Done (and What went wrong when a clip failed). The bar only
  reports clicks; Clips.svelte acts on the selection.
-->
<script lang="ts">
  import '../../styles/tokens-clips.css';
  import { tick } from 'svelte';
  import { batchFraction, progressText } from '../../lib/batch-export';
  import { percentText } from '../../lib/export-presets';
  import { formatBytes } from '../../lib/format';
  import { batchExport } from '../../lib/stores/batch-export.svelte';
  import Buddy from '../../lib/ui/Buddy.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import Confetti from '../../lib/ui/Confetti.svelte';
  import Popover from '../../lib/ui/Popover.svelte';
  import ProgressBar from '../../lib/ui/ProgressBar.svelte';

  interface Props {
    /** Selected clips that are shown. */
    count: number;
    /** Their size together. */
    bytes: number;
    /** Every clip shown is selected (Select all is hidden). */
    allSelected: boolean;
    /** Some selected clip can be exported (it can be read, and FFmpeg can be used). */
    canExport: boolean;
    /** Some selected clip can be copied (it can be read). */
    canCopy: boolean;
    onselectall: () => void;
    onclear: () => void;
    onexport: (anchor: HTMLElement) => void;
    oncopy: () => void;
    onreveal: () => void;
    ondelete: (anchor: HTMLElement) => void;
    /** Explorer with the exported files selected. */
    onrevealexports: () => void;
    /** The card that lists the clips that could not be exported. */
    onfailures: () => void;
    /** The Export… button, for the export popover's anchor. */
    exportEl?: HTMLButtonElement | undefined;
  }

  let {
    count,
    bytes,
    allSelected,
    canExport,
    canCopy,
    onselectall,
    onclear,
    onexport,
    oncopy,
    onreveal,
    ondelete,
    onrevealexports,
    onfailures,
    exportEl = $bindable(),
  }: Props = $props();

  let bar: HTMLDivElement | undefined = $state();
  let stopEl: HTMLButtonElement | undefined = $state();
  let keepEl: HTMLButtonElement | undefined = $state();
  let doneEl: HTMLButtonElement | undefined = $state();

  const phase = $derived(batchExport.phase);
  const done = $derived(batchExport.done);
  const fraction = $derived(batchFraction(batchExport.item, batchExport.items, batchExport.fraction));

  // Focus follows the bar's state when it was in the bar (or nowhere), so keyboard users stay
  // in place: Stop while exporting, Done afterwards.
  let lastPhase = batchExport.phase;
  $effect(() => {
    const p = phase;
    if (p === lastPhase) return;
    lastPhase = p;
    const active = document.activeElement;
    const inBar = active === document.body || (bar !== undefined && bar.contains(active)) || active?.closest('[role="dialog"]') !== null;
    if (!inBar) return;
    void tick().then(() => {
      if (p === 'running') stopEl?.focus();
      else if (p === 'done') doneEl?.focus();
    });
  });

  // "Keep going" is focused when the stop popover opens (it is the second button).
  $effect(() => {
    if (batchExport.confirmStop && keepEl) keepEl.focus({ preventScroll: true });
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions (Escape from any of its buttons clears, as in the grid) -->
<div
  class="bar"
  bind:this={bar}
  role="region"
  aria-label={phase === 'idle' ? 'Selected clips' : 'Export'}
  onkeydown={(e) => {
    if (e.key === 'Escape' && phase === 'idle' && !e.defaultPrevented) {
      e.preventDefault();
      onclear();
    }
  }}
>
  {#if phase === 'running'}
    <div class="progress">
      <span class="what label" aria-live="polite">
        {batchExport.stopping ? 'Stopping' : progressText(batchExport.item, batchExport.items)}
      </span>
      <span class="percent num">{percentText(fraction)}</span>
      <span class="meter"><ProgressBar {fraction} label="Export progress" raised /></span>
    </div>
    <Button bind:el={stopEl} disabled={batchExport.stopping} onclick={() => batchExport.askStop()}>Stop</Button>
    <Popover bind:open={batchExport.confirmStop} anchor={stopEl} placement="top" label="Stop exporting?" autofocus={false}>
      <div class="confirm">
        <p class="body">Stop exporting?</p>
        <p class="small note">The clips saved so far are kept.</p>
        <div class="buttons">
          <Button onclick={() => batchExport.stop()}>Stop export</Button>
          <Button bind:el={keepEl} variant="primary" onclick={() => (batchExport.confirmStop = false)}>Keep going</Button>
        </div>
      </div>
    </Popover>
  {:else if phase === 'done' && done}
    {@const o = done.outcome}
    <div class="result" role="status">
      <span class="buddy">
        <Buddy pose={o.success ? 'yay' : 'oops'} size="var(--buddy-s)" />
        {#if o.success}<span class="burst"><Confetti auto /></span>{/if}
      </span>
      <span class="label">{o.headline}</span>
      {#if o.size !== null}<span class="num size">{formatBytes(o.size, { precise: true })}</span>{/if}
      {#if o.problem}
        <span class="small warn">{o.problem}</span>
      {:else if done.copied}
        <span class="small quiet">Copied to clipboard</span>
      {:else if done.copyError}
        <span class="small warn" title={done.copyError}>Could not copy to the clipboard</span>
      {/if}
    </div>
    <div class="actions">
      {#if done.failures.length > 0}<Button variant="ghost" onclick={onfailures}>What went wrong</Button>{/if}
      {#if done.outputs.length > 0}<Button onclick={onrevealexports}>Show in folder</Button>{/if}
      <Button bind:el={doneEl} onclick={() => batchExport.dismiss()}>Done</Button>
    </div>
  {:else}
    <Button variant="ghost" compact icon="close" label="Clear selection" shortcut="Esc" onclick={onclear} />
    <span class="count">
      <span class="label">{count} selected</span>
      <span class="num size">{formatBytes(bytes)}</span>
    </span>
    {#if !allSelected}<Button variant="ghost" onclick={onselectall}>Select all</Button>{/if}
    <span class="divider" aria-hidden="true"></span>
    <div class="actions">
      <Button bind:el={exportEl} variant="primary" icon="sparkle" disabled={!canExport} onclick={(e) => onexport(e.currentTarget)}>
        Export…
      </Button>
      <Button icon="copy" disabled={!canCopy} onclick={oncopy}>Copy</Button>
      <Button icon="folder" onclick={onreveal}>Show in folder</Button>
      <Button icon="trash" onclick={(e) => ondelete(e.currentTarget)}>Delete</Button>
    </div>
  {/if}
</div>

<style>
  /* A pill floating over the grid: --bg-2, the popover border and shadow, padding 8, parts 8
     apart. It rises into place once as it appears. */
  .bar {
    display: flex;
    align-items: center;
    gap: var(--clips-bar-gap);
    max-width: 100%;
    height: var(--clips-bar-h);
    padding: 0 var(--clips-bar-pad);
    border: var(--hairline) solid var(--line-2);
    border-radius: var(--r-pill);
    background: var(--bg-2);
    box-shadow: var(--shadow-float);
    box-sizing: border-box;
    animation: rise var(--t-panel) var(--ease-spring);
  }

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(var(--clips-bar-rise));
    }
  }

  .count,
  .result,
  .progress {
    display: flex;
    align-items: center;
    gap: var(--clips-bar-gap);
    min-width: 0;
    white-space: nowrap;
  }

  /* The first text stands 4 px further in than the buttons, so it does not touch the edge. */
  .result,
  .progress {
    padding-left: var(--s-4);
  }

  .size {
    color: var(--fg-1);
  }

  .divider {
    flex: none;
    width: var(--hairline);
    height: var(--clips-check);
    background: var(--line-2);
  }

  .actions {
    display: flex;
    align-items: center;
    gap: var(--clips-bar-gap);
    flex: none;
  }

  .percent {
    flex: none;
    font-weight: var(--fw-bold);
  }

  .meter {
    display: block;
    width: var(--clips-bar-progress-w);
    padding: 0 var(--s-8);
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

  .quiet {
    color: var(--fg-1);
  }

  .warn {
    color: var(--warn);
  }

  .confirm {
    display: flex;
    flex-direction: column;
    gap: var(--s-8);
    padding: var(--s-8);
  }

  .confirm p {
    margin: 0;
  }

  .note {
    color: var(--fg-1);
  }

  .buttons {
    display: flex;
    gap: var(--s-8);
    margin-top: var(--s-4);
  }
</style>
