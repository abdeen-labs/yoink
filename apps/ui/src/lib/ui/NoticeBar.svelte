<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts">
  import Button from './Button.svelte';
  import Icon from './Icon.svelte';

  interface Props {
    tone?: 'warn' | 'err';
    message: string;
    /** The one text action at the right. */
    action?: string | undefined;
    onaction?: () => void;
    actionDisabled?: boolean;
  }

  let { tone = 'warn', message, action, onaction, actionDisabled = false }: Props = $props();
</script>

<div class="notice {tone}" role={tone === 'err' ? 'alert' : 'status'}>
  <span class="icon"><Icon name="warning" label={tone === 'err' ? 'Error' : 'Warning'} /></span>
  <span class="message body">{message}</span>
  {#if action}
    <Button variant="ghost" disabled={actionDisabled} onclick={onaction}>{action}</Button>
  {/if}
</div>

<style>
  .notice {
    display: flex;
    align-items: center;
    gap: var(--s-8);
    height: var(--notice-h);
    padding: 0 var(--s-4) 0 var(--s-16);
    background: var(--bg-2);
    border-bottom: var(--hairline) solid var(--line-1);
    color: var(--fg-0);
    flex: none;
  }

  .icon {
    display: flex;
  }

  .warn .icon {
    color: var(--warn);
  }

  .err .icon {
    color: var(--err);
  }

  .message {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
