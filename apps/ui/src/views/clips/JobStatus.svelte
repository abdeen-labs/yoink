<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  What a floating bar shows while clips are exported or shared, and afterwards (ui-spec 5.5,
  5.6), as the parts of a FloatingBar. Exporting: which clip, the progress bar and Stop, which
  asks first; then what was saved, with Show in folder and Done. Sharing: the same progress, and
  Stop at once, since nothing is kept; then that it can be pasted, the size of the copies, which
  makes them again when it is changed, and Done.
-->
<script lang="ts">
  import '../../styles/tokens-clips.css';
  import { batchFraction, progressText } from '../../lib/batch-export';
  import { percentText } from '../../lib/export-presets';
  import { formatBytes } from '../../lib/format';
  import { SHARE_SIZES, shareProgressText } from '../../lib/share';
  import { batchExport } from '../../lib/stores/batch-export.svelte';
  import Buddy from '../../lib/ui/Buddy.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import Confetti from '../../lib/ui/Confetti.svelte';
  import Keys from '../../lib/ui/Keys.svelte';
  import Popover from '../../lib/ui/Popover.svelte';
  import ProgressBar from '../../lib/ui/ProgressBar.svelte';
  import Select from '../../lib/ui/Select.svelte';

  interface Props {
    /** Explorer with the exported files selected. */
    onrevealexports?: (() => void) | undefined;
    /** The card that lists the clips that could not be exported or shared. */
    onfailures: () => void;
    stopEl?: HTMLButtonElement | undefined;
    doneEl?: HTMLButtonElement | undefined;
  }

  let { onrevealexports, onfailures, stopEl = $bindable(), doneEl = $bindable() }: Props = $props();

  let keepEl: HTMLButtonElement | undefined = $state();

  const share = $derived(batchExport.kind === 'share');
  const done = $derived(batchExport.done);
  const fraction = $derived(batchFraction(batchExport.item, batchExport.items, batchExport.fraction));
  const running = $derived.by(() => {
    if (batchExport.stopping) return 'Stopping';
    const text = share ? shareProgressText : progressText;
    return text(batchExport.item, batchExport.items);
  });

  // "Keep going" is focused when the stop popover opens (it is the second button).
  $effect(() => {
    if (batchExport.confirmStop && keepEl) keepEl.focus({ preventScroll: true });
  });
</script>

{#if batchExport.phase === 'running'}
  <div class="progress">
    <span class="what label" aria-live="polite">{running}</span>
    <span class="percent num">{percentText(fraction)}</span>
    <span class="meter"><ProgressBar {fraction} label={share ? 'Share progress' : 'Export progress'} raised /></span>
  </div>
  <Button bind:el={stopEl} disabled={batchExport.stopping} onclick={() => (share ? batchExport.stop() : batchExport.askStop())}>Stop</Button>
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
{:else if batchExport.phase === 'done' && done}
  {const o = $derived(done.outcome)}
  <div class="result" role="status">
    <span class="buddy">
      <Buddy pose={o.success ? 'yay' : 'oops'} size="var(--buddy-s)" />
      {#if o.success}<span class="burst"><Confetti auto /></span>{/if}
    </span>
    <span class="label">{o.headline}</span>
    {#if o.size !== null}<span class="num size">{formatBytes(o.size, { precise: true })}</span>{/if}
    {#if o.problem}
      <span class="small warn" title={o.problem}>{o.problem}</span>
    {:else if share}
      <span class="small quiet">Press <Keys combo="Ctrl+V" /> in your chat</span>
    {:else if done.copied}
      <span class="small quiet">Copied to clipboard</span>
    {:else if done.copyError}
      <span class="small warn" title={done.copyError}>Could not copy to the clipboard</span>
    {/if}
  </div>
  <div class="actions">
    {#if done.failures.length > (share && o.saved === 0 && batchExport.items === 1 ? 1 : 0)}
      <Button variant="ghost" onclick={onfailures}>What went wrong</Button>
    {/if}
    {#if share}
      {#if !done.copied}<Button onclick={() => void batchExport.shareAgain()}>Try again</Button>{/if}
      <Select label="Size of the copy" options={SHARE_SIZES} value={batchExport.shareSize} onchange={(v) => batchExport.setShareSize(v)} />
    {:else if done.outputs.length > 0 && onrevealexports}
      <Button onclick={onrevealexports}>Show in folder</Button>
    {/if}
    <Button bind:el={doneEl} onclick={() => batchExport.dismiss()}>Done</Button>
  </div>
{/if}

<style>
  /* The first text stands 4 px further in than the buttons, so it does not touch the edge. */
  .result,
  .progress {
    display: flex;
    align-items: center;
    gap: var(--clips-bar-gap);
    min-width: 0;
    padding-left: var(--s-4);
    white-space: nowrap;
  }

  .size {
    color: var(--fg-1);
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

  /* A long reason gives way before the buttons do; the whole of it is in its tooltip. */
  .warn {
    min-width: 0;
    overflow: hidden;
    color: var(--warn);
    text-overflow: ellipsis;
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
