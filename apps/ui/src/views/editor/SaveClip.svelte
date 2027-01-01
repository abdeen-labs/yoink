<!-- SPDX-License-Identifier: MPL-2.0
     Copyright Abdeen Industries -->
<!--
  The content of the card that saves a trim and a crop (ui-spec 6.3, D-65): the clip's length and
  picture now and after, and the two ways to save, each with what it does beside its button. The
  safe one comes first; the one that deletes is red and says that it cannot be undone. A crop
  takes a while: its progress and Cancel show under them.
-->
<script lang="ts">
  import { clipSave } from '../../lib/stores/clip-save.svelte';
  import { planText, wayTexts } from '../../lib/clip-save';
  import { percentText } from '../../lib/export-presets';
  import Button from '../../lib/ui/Button.svelte';
  import ProgressBar from '../../lib/ui/ProgressBar.svelte';

  const text = $derived(clipSave.plan ? planText(clipSave.plan, clipSave.edits, clipSave.size) : null);
  const ways = $derived(wayTexts(clipSave.edits));
  const disabled = $derived(!clipSave.plan?.changes || clipSave.running !== null);
</script>

<div class="save">
  <div class="changes" aria-live="polite">
    {#if text}
      {#each text.changes as c (c.name)}
        <p class="change">
          <span class="sr-only">{c.name}</span>
          <span class="num before">{c.before}</span>
          <span aria-hidden="true">→</span>
          <span class="sr-only">becomes</span>
          <span class="num after">{c.after}</span>
        </p>
      {/each}
    {:else if !clipSave.error}
      <span class="small wait">Calculating…</span>
    {/if}
  </div>
  {#if text?.note}<p class="small note">{text.note}</p>{/if}

  <div class="way">
    <div class="what">
      <span class="label">Keep both</span>
      <span class="small help">{ways.keep} as a new clip. The original stays unchanged.</span>
    </div>
    <Button {disabled} onclick={() => void clipSave.save(true)}>
      {clipSave.running === 'new' ? 'Saving…' : 'Save as new clip'}
    </Button>
  </div>
  <div class="way">
    <div class="what">
      <span class="label">Overwrite original clip</span>
      <span class="small help">
        <strong>Permanent.</strong> {ways.lost} and cannot be recovered.
      </span>
    </div>
    <Button variant="danger" {disabled} onclick={() => void clipSave.save(false)}>
      {clipSave.running === 'replace' ? 'Saving…' : 'Save'}
    </Button>
  </div>

  {#if clipSave.progress}
    <div class="progress">
      <div class="bar"><ProgressBar fraction={clipSave.progress.fraction} label="Saving" raised /></div>
      <span class="num percent" aria-hidden="true">{percentText(clipSave.progress.fraction)}</span>
      <Button disabled={clipSave.stopping} onclick={() => clipSave.cancel()}>{clipSave.stopping ? 'Canceling…' : 'Cancel'}</Button>
    </div>
  {/if}

  {#if clipSave.error}<p class="small error" role="alert">Save failed: {clipSave.error}</p>{/if}
</div>

<style>
  .save {
    display: flex;
    flex-direction: column;
    gap: var(--s-12);
  }

  p {
    margin: 0;
  }

  .changes {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-4) var(--s-24);
  }

  .change {
    display: flex;
    align-items: baseline;
    gap: var(--s-8);
    color: var(--fg-2);
  }

  .progress {
    display: flex;
    align-items: center;
    gap: var(--s-12);
  }

  .bar {
    flex: 1;
    min-width: 0;
  }

  .percent {
    color: var(--fg-1);
  }

  .after {
    color: var(--fg-0);
    font-weight: var(--fw-bold);
  }

  .note,
  .help {
    color: var(--fg-1);
  }

  .wait {
    color: var(--fg-2);
  }

  /* One way to save: what it does, and its button at the right. */
  .way {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--s-16);
    padding: var(--s-12) var(--s-16);
    border-radius: var(--r-2);
    background: var(--bg-1);
  }

  .what {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  strong {
    color: var(--fg-0);
    font-weight: var(--fw-bold);
  }

  .error {
    color: var(--err);
    overflow-wrap: anywhere;
  }
</style>
