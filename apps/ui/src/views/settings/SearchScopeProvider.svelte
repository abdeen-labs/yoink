<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- Makes a search scope (a section, an Audio track) the scope of the rows inside it. -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { provideScope, type SearchScope } from './search.svelte';

  interface Props {
    scope: SearchScope;
    children: Snippet;
  }

  let { scope, children }: Props = $props();

  // The scope of a mounted provider never changes (each section and track has one for good).
  // svelte-ignore state_referenced_locally
  provideScope(scope);
</script>

{@render children()}
