<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The selection bar of the library (ui-spec 5.5): a pill floating at the bottom of the grid.
  With clips selected it says how many and how large they are, and holds what can be done to all
  of them: Select all, Export…, Share, Copy, Show in folder and Delete, and a round Clear. While
  clips are exported or shared, and afterwards, it shows that instead (JobStatus). The bar only
  reports clicks; Clips.svelte acts on the selection.
-->
<script lang="ts">
  import '../../styles/tokens-clips.css';
  import { tick } from 'svelte';
  import { formatBytes } from '../../lib/format';
  import { SHARE_TIP } from '../../lib/share';
  import { batchExport } from '../../lib/stores/batch-export.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import FloatingBar from './FloatingBar.svelte';
  import JobStatus from './JobStatus.svelte';
  import { tooltip } from '../../lib/ui/tooltip-action.svelte';

  interface Props {
    /** Selected clips that are shown. */
    count: number;
    /** Their size together. */
    bytes: number;
    /** Every clip shown is selected (Select all is hidden). */
    allSelected: boolean;
    /** Some selected clip can be exported or shared (it can be read, and FFmpeg can be used). */
    canExport: boolean;
    /** Some selected clip can be copied (it can be read). */
    canCopy: boolean;
    onselectall: () => void;
    onclear: () => void;
    onexport: (anchor: HTMLElement) => void;
    onshare: () => void;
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
    onshare,
    oncopy,
    onreveal,
    ondelete,
    onrevealexports,
    onfailures,
    exportEl = $bindable(),
  }: Props = $props();

  let bar: HTMLDivElement | undefined = $state();
  let stopEl: HTMLButtonElement | undefined = $state();
  let doneEl: HTMLButtonElement | undefined = $state();

  const phase = $derived(batchExport.phase);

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
</script>

<FloatingBar
  bind:el={bar}
  label={phase === 'idle' ? 'Selected clips' : batchExport.kind === 'share' ? 'Share' : 'Export'}
  onkeydown={(e) => {
    if (e.key === 'Escape' && phase === 'idle' && !e.defaultPrevented) {
      e.preventDefault();
      onclear();
    }
  }}
>
  {#if phase !== 'idle'}
    <JobStatus {onrevealexports} {onfailures} bind:stopEl bind:doneEl />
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
      <span class="tip" {@attach tooltip(() => SHARE_TIP)}><Button icon="share" disabled={!canExport} onclick={onshare}>Share</Button></span>
      <Button icon="copy" disabled={!canCopy} onclick={oncopy}>Copy</Button>
      <Button icon="folder" label="Show in folder" onclick={onreveal} />
      <Button icon="trash" onclick={(e) => ondelete(e.currentTarget)}>Delete</Button>
    </div>
  {/if}
</FloatingBar>

<style>
  .count {
    display: flex;
    align-items: center;
    gap: var(--clips-bar-gap);
    min-width: 0;
    white-space: nowrap;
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

  .tip {
    display: inline-flex;
  }

  .actions {
    display: flex;
    align-items: center;
    gap: var(--clips-bar-gap);
    flex: none;
  }
</style>
