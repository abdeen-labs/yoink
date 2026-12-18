<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  One settings row (ui-spec 8): a 240 px label column (label in `body` --fg-0, optional help in
  `small` --fg-1), then the control cell. The control's line holds the control and, after it,
  the inline status (which wraps below when there is no room, never resizing the control). An
  optional `below` line under it holds occasional text buttons (`Use suggested`), so they come
  and go without moving anything above. The control gets the label's id for `aria-labelledby`.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import InlineStatus, { type StatusMessage } from './InlineStatus.svelte';

  interface Props {
    label: string;
    help?: string | undefined;
    /** Inline status beside the control. */
    status?: StatusMessage | null;
    /**
     * A switched-off track's rows: label, help and controls in --fg-3, the colour of disabled
     * controls, while the controls stay usable.
     */
    dim?: boolean;
    /** Focus entered (true) or left (false) the control cell. */
    onediting?: (editing: boolean) => void;
    /** The control; receives the label's id. */
    children: Snippet<[string]>;
    /** A second line under the control (occasional text buttons). */
    below?: Snippet | undefined;
  }

  let { label, help, status = null, dim = false, onediting, children, below }: Props = $props();
  const uid = $props.id();
  const id = `setting-row-${uid}`;
</script>

<div class="row" class:dim>
  <div class="label-cell">
    <span class="body name" {id}>{label}</span>
    {#if help}<span class="small help">{help}</span>{/if}
  </div>
  <div
    class="control"
    role="presentation"
    onfocusin={() => onediting?.(true)}
    onfocusout={(e) => {
      const to = e.relatedTarget;
      if (!(to instanceof Node && e.currentTarget.contains(to))) onediting?.(false);
    }}
  >
    <div class="line">
      {@render children(id)}
      <InlineStatus message={status} />
    </div>
    {#if below}<div class="below">{@render below()}</div>{/if}
  </div>
</div>

<style>
  .row {
    display: grid;
    grid-template-columns: var(--settings-label-w) minmax(0, 1fr);
    column-gap: var(--s-16);
    align-items: start;
  }

  /* The label line sits level with the middle of a 28 px control. */
  .label-cell {
    display: flex;
    flex-direction: column;
    padding-top: calc((var(--control-h) - var(--lh-body)) / 2);
    min-width: 0;
  }

  .name {
    color: var(--fg-0);
  }

  .help {
    color: var(--fg-1);
  }

  .dim .name,
  .dim .help {
    color: var(--fg-3);
  }

  /* The controls of a dimmed row take the disabled colour (--fg-3) without being disabled. */
  .dim .control :global(:is(select, input, button, .chevron, .unit, .text, [role='radio'])) {
    color: var(--fg-3);
  }

  .dim .control :global(:is(.fill, .thumb)) {
    background: var(--fg-3);
  }

  .control {
    display: flex;
    flex-direction: column;
    gap: var(--s-8);
    min-width: 0;
  }

  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s-8) var(--s-12);
    min-height: var(--control-h);
    min-width: 0;
  }

  .below {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-8);
  }

  /* No button to show: no line, and no gap for it. */
  .below:empty {
    display: none;
  }

  /* A text button that starts the line: its label, not its padding, lines up with the controls
     above (8.1). The hover background reaches into the gap before the column. */
  .below :global(.btn.ghost:first-child) {
    margin-left: calc((var(--s-12) + var(--hairline)) * -1);
  }
</style>
