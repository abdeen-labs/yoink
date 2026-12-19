<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts">
  import Button from './Button.svelte';
  import Icon from './Icon.svelte';

  interface Props {
    /** `ok`: good news (Yoink was updated), with the mark's sparkle instead of the warning. */
    tone?: 'warn' | 'err' | 'ok';
    message: string;
    /** The one text action at the right. */
    action?: string | undefined;
    onaction?: () => void;
    actionDisabled?: boolean;
    /** With it, a round close button at the end dismisses the banner. */
    ondismiss?: (() => void) | undefined;
  }

  let { tone = 'warn', message, action, onaction, actionDisabled = false, ondismiss }: Props = $props();
</script>

<div class="notice {tone}" role={tone === 'err' ? 'alert' : 'status'}>
  <span class="icon">
    {#if tone === 'ok'}
      <Icon name="sparkle" />
    {:else}
      <Icon name="warning" label={tone === 'err' ? 'Error' : 'Warning'} />
    {/if}
  </span>
  <span class="message body">{message}</span>
  {#if action}
    <Button variant="ghost" disabled={actionDisabled} onclick={onaction}>{action}</Button>
  {/if}
  {#if ondismiss}
    <Button variant="ghost" compact icon="close" label="Dismiss" onclick={ondismiss} />
  {/if}
</div>

<style>
  /* A rounded banner (ui-spec 3, "Notice banner"): a tint of the tone, the warning icon in the
     tone, the message, one text action at the right. Long messages wrap. */
  .notice {
    display: flex;
    align-items: center;
    gap: var(--s-8);
    min-height: var(--notice-h);
    padding: 0 var(--s-8) 0 var(--s-12);
    border-radius: var(--r-2);
    color: var(--fg-0);
    flex: none;
  }

  .warn {
    background: var(--warn-soft);
  }

  .err {
    background: var(--err-soft);
  }

  .ok {
    background: var(--ok-soft);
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

  /* The mark's sparkle, in the mark's color. */
  .ok .icon {
    color: var(--accent);
  }

  .message {
    flex: 1;
    min-width: 0;
    padding: var(--s-8) 0;
    overflow-wrap: anywhere;
  }
</style>
