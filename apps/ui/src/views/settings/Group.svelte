<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A card of settings rows that belong together (ui-spec 8), split by hairlines. A title and a note
  are optional; a track of Audio puts its own line there (`head`). For the search (8.1) it is a
  scope named after its title: hidden when nothing in it is found, shown whole when the query names
  it.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { highlightParts } from '../../lib/settings-search';
  import { currentScope, type SearchScope } from './search.svelte';
  import SearchScopeProvider from './SearchScopeProvider.svelte';

  interface Props {
    title?: string;
    note?: string;
    /** Its search scope, when the section made one (an Audio track). */
    scope?: SearchScope;
    /** A line of the section's own at the top. */
    head?: Snippet;
    children: Snippet;
  }

  let { title, note, scope, head, children }: Props = $props();

  // The title and the scope never change while it is mounted.
  // svelte-ignore state_referenced_locally
  const own = scope ?? currentScope().child(title ? [title] : []);
  const uid = $props.id();
  const id = `settings-group-${uid}`;
</script>

<div class="group" role={title ? 'group' : undefined} aria-labelledby={title ? id : undefined} hidden={!own.shown}>
  {#if title}
    <div class="head">
      <h3 class="label" {id}
        >{#each highlightParts(title, own.search.terms) as part, i (i)}{#if part.hit}<mark class="hit">{part.text}</mark
            >{:else}{part.text}{/if}{/each}</h3
      >
      {#if note}<p class="small note">{note}</p>{/if}
    </div>
  {/if}
  {#if head}<div class="head">{@render head()}</div>{/if}
  <div class="rows">
    <SearchScopeProvider scope={own}>{@render children()}</SearchScopeProvider>
  </div>
</div>

<style>
  .group {
    padding: var(--set-card-pad-y) var(--set-card-pad-x);
    border-radius: var(--r-3);
    background: var(--bg-1);
  }

  .group[hidden] {
    display: none;
  }

  .head {
    padding: var(--set-group-head-pad) 0 var(--s-4);
  }

  h3 {
    margin: 0;
    color: var(--fg-0);
  }

  .note {
    margin: 0;
    color: var(--fg-1);
  }

  /* A hairline between shown rows only, so a hidden row leaves none behind (8.1, search). */
  .rows > :global(.row:not([hidden]) ~ .row:not([hidden])) {
    border-top: var(--hairline) solid var(--line-1);
  }

  .hit {
    border-radius: var(--set-hit-r);
    background: var(--set-hit-bg);
    color: inherit;
  }
</style>
