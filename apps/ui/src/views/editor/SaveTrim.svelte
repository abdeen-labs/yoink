<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The content of the card "Save this trim" (ui-spec 6.3, D-65): how long the clip is now and will
  be, and the two ways to save it, each with what it does beside its button. The safe one
  comes first; the one that deletes is red and says that it cannot be undone.
-->
<script lang="ts">
  import { trimSave } from '../../lib/stores/trim-save.svelte';
  import { planText } from '../../lib/trim-save';
  import Button from '../../lib/ui/Button.svelte';

  const text = $derived(trimSave.plan ? planText(trimSave.plan, trimSave.inS) : null);
  const disabled = $derived(!trimSave.plan?.changes || trimSave.running !== null);
</script>

<div class="save">
  <p class="lengths" aria-live="polite">
    {#if text}
      <span class="sr-only">Clip length</span>
      <span class="num before">{text.before}</span>
      <span aria-hidden="true">→</span>
      <span class="sr-only">becomes</span>
      <span class="num after">{text.after}</span>
    {:else if !trimSave.error}
      <span class="small wait">One moment…</span>
    {/if}
  </p>
  {#if text?.note}<p class="small note">{text.note}</p>{/if}

  <div class="way">
    <div class="what">
      <span class="label">Keep both</span>
      <span class="small help">The trimmed part becomes a new clip. This one stays as it is.</span>
    </div>
    <Button {disabled} onclick={() => void trimSave.save(true)}>
      {trimSave.running === 'new' ? 'Saving…' : 'Save as new clip'}
    </Button>
  </div>
  <div class="way">
    <div class="what">
      <span class="label">Keep only the trimmed part</span>
      <span class="small help">
        <strong>This is permanent.</strong> Everything you trimmed off is deleted from the clip and cannot be brought back.
      </span>
    </div>
    <Button variant="danger" {disabled} onclick={() => void trimSave.save(false)}>
      {trimSave.running === 'replace' ? 'Saving…' : 'Save'}
    </Button>
  </div>

  {#if trimSave.error}<p class="small error" role="alert">Not saved: {trimSave.error}</p>{/if}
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

  .lengths {
    display: flex;
    align-items: baseline;
    gap: var(--s-8);
    color: var(--fg-2);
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
