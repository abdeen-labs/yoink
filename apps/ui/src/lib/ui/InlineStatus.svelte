<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts" module>
  export interface StatusMessage {
    text: string;
    tone: 'ok' | 'warn' | 'err';
    /** Disappears after --t-status (3 s). */
    transient?: boolean;
  }
</script>

<script lang="ts">
  import { tokenMs } from './tokens';

  interface Props {
    /** The message; a new object restarts the timer of a transient one. */
    message: StatusMessage | null;
  }

  let { message }: Props = $props();
  // Raw: a deep proxy of a plain message would never equal it, and the timer would not clear it.
  let visible: StatusMessage | null = $state.raw(null);

  $effect(() => {
    const m = message;
    visible = m;
    if (!m?.transient) return;
    const timer = setTimeout(() => {
      if (visible === m) visible = null;
    }, tokenMs('--t-status'));
    return () => clearTimeout(timer);
  });
</script>

<span class="status small" role="status">
  {#if visible}<span class={visible.tone}>{visible.text}</span>{/if}
</span>

<style>
  .status {
    display: inline-flex;
    min-width: 0;
    font-weight: var(--fw-bold);
  }

  .ok {
    color: var(--ok);
  }

  .warn {
    color: var(--warn);
  }

  .err {
    color: var(--err);
  }
</style>
