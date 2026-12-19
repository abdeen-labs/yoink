<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  Content of a settings section that is not a row but is searched like one (8.1), and that is
  not always rendered: the Storage clip count. It counts as a result only while it is rendered; the
  content gets whether it is shown.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { searchUnit } from './search.svelte';

  interface Props {
    /** The words it is found by. */
    words: readonly (string | null | undefined)[];
    children: Snippet<[boolean]>;
  }

  let { words, children }: Props = $props();

  const search = searchUnit(() => words);
</script>

{@render children(search.shown)}
