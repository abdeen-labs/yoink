<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  Release notes (ui-spec 4.3): a changelog section's body as subheadings, lists and paragraphs
  with bold and code runs (lib/changelog.ts). Plain Svelte text only, never {@html}: the notes of
  an update come from the network.
-->
<script lang="ts">
  import { parseNotes, type Inline } from '../changelog';

  interface Props {
    /** The body of one version's section. */
    body: string;
    /** Shown when the body has nothing in it. */
    empty: string;
    /** The level of the subheadings (`### Added`), under the heading around the notes. */
    level?: 3 | 4;
  }

  let { body, empty, level = 3 }: Props = $props();

  const blocks = $derived(parseNotes(body));
</script>

{#snippet runs(list: Inline[])}
  {#each list as run, i (i)}
    {#if run.kind === 'bold'}<strong>{run.text}</strong>{:else if run.kind === 'code'}<code>{run.text}</code>{:else}{run.text}{/if}
  {/each}
{/snippet}

<div class="notes">
  {#each blocks as block, i (i)}
    {#if block.kind === 'heading'}
      <svelte:element this={`h${level}`} class="label heading">{@render runs(block.text)}</svelte:element>
    {:else if block.kind === 'list'}
      <ul class="body">
        {#each block.items as item, j (j)}
          <li>{@render runs(item)}</li>
        {/each}
      </ul>
    {:else}
      <p class="body">{@render runs(block.text)}</p>
    {/if}
  {:else}
    <p class="body none">{empty}</p>
  {/each}
</div>

<style>
  .notes {
    display: flex;
    flex-direction: column;
    gap: var(--s-8);
    min-width: 0;
    color: var(--fg-1);
    overflow-wrap: anywhere;
  }

  .heading {
    margin: 0;
    color: var(--fg-0);
  }

  /* A subheading after text gets a little more room above it than the gap. */
  .notes > :global(* + .heading) {
    margin-top: var(--s-4);
  }

  p,
  ul {
    margin: 0;
  }

  ul {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    padding-left: var(--s-16);
    /* base.css takes the markers off lists; notes keep theirs. */
    list-style: disc;
  }

  li::marker {
    color: var(--fg-2);
  }

  strong {
    font-weight: var(--fw-bold);
    color: var(--fg-0);
  }

  /* Code in the notes is a word set apart, in Allo like everything else (2.2: no monospace). */
  code {
    padding: 0 var(--s-4);
    border-radius: var(--r-1);
    background: var(--bg-3);
    color: var(--fg-0);
    font: inherit;
  }

  .none {
    color: var(--fg-2);
  }
</style>
