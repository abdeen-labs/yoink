<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  One settings row (ui-spec 8): a 240 px label column, 16 px from the control column (label in `body` --fg-0, optional help in
  `small` --fg-1), then the control cell. The control's line holds the control and, after it,
  the inline status (which wraps below when there is no room, never resizing the control). An
  optional `below` line under it holds occasional text buttons (`Use suggested`), so they come
  and go without moving anything above. The control gets the label's id for `aria-labelledby`.
  The settings search (8.1) hides a row that is not found (`hidden`: out of the layout, the tab
  order and the accessibility tree, while the control stays mounted) and marks the found terms
  in its label and help.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import '../../styles/tokens-settings.css';
  import { highlightParts } from '../settings-search';
  import InlineStatus, { type StatusMessage } from './InlineStatus.svelte';

  interface Props {
    label: string;
    help?: string | undefined;
    /** Inline status beside the control. */
    status?: StatusMessage | null;
    /**
     * A switched-off track's rows: label, help and controls in --fg-3, the color of disabled
     * controls, while the controls stay usable.
     */
    dim?: boolean;
    /** Focus entered (true) or left (false) the control cell. */
    onediting?: (editing: boolean) => void;
    /** The control; receives the label's id. */
    children: Snippet<[string]>;
    /** A second line under the control (occasional text buttons). */
    below?: Snippet | undefined;
    /** Not found by the settings search: hidden, still mounted. */
    hidden?: boolean;
    /** The search's terms, marked where they appear in the label and help. */
    terms?: readonly string[];
  }

  let { label, help, status = null, dim = false, onediting, children, below, hidden = false, terms = [] }: Props = $props();
  const uid = $props.id();
  const id = `setting-row-${uid}`;
</script>

{#snippet marked(text: string)}
  {#each highlightParts(text, terms) as part, i (i)}{#if part.hit}<mark class="hit">{part.text}</mark>{:else}{part.text}{/if}{/each}
{/snippet}

<div class="row" class:dim {hidden}>
  <div class="label-cell">
    <span class="body name" {id}>{@render marked(label)}</span>
    {#if help}<span class="small help">{@render marked(help)}</span>{/if}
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
    grid-template-columns: var(--set-label-w) minmax(0, 1fr);
    column-gap: var(--set-col-gap);
    align-items: start;
  }

  .row[hidden] {
    display: none;
  }

  /* A found term (8.1): a soft lilac tint behind the text, which keeps its color. */
  .hit {
    border-radius: var(--set-hit-r);
    background: var(--set-hit-bg);
    color: inherit;
  }

  /* The label's first line sits level with the middle of a 32 px control. */
  .label-cell {
    display: flex;
    flex-direction: column;
    padding-top: calc((var(--h-control) - var(--lh-body)) / 2);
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

  /* The controls of a dimmed row take the disabled color (--fg-3) without being disabled. */
  .dim .control :global(:is(select, input, button, .chevron, .unit, .text, [role='radio'])) {
    color: var(--fg-3);
  }

  .dim .control :global(:is(.fill, .thumb)) {
    background: var(--fg-3);
  }

  .control {
    display: flex;
    flex-direction: column;
    gap: var(--set-line-gap-y);
    min-width: 0;
  }

  .line {
    position: relative;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--set-line-gap-y) var(--set-line-gap-x);
    min-height: var(--h-control);
    min-width: 0;
  }

  /* No status: the empty live region takes no room (not even the gap before it), so it never
     wraps onto a line of its own. It stays rendered so a status appearing is announced. */
  .line > :global(.status:empty) {
    position: absolute;
  }

  .below {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--set-line-gap-y);
  }

  /* No button to show: no line, and no gap for it. */
  .below:empty {
    display: none;
  }

  /* A text button that starts the line: its label, not its padding, lines up with the controls
     above (8.1). The hover background reaches into the gap before the column. */
  .below :global(.btn.ghost:first-child) {
    margin-left: calc(var(--btn-text-inset) * -1);
  }
</style>
