<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  One settings row (ui-spec 8): what it is at the left (the label in `label` --fg-0, optional help in
  `small` --fg-1) and the control at the right, or under it when the control needs the whole width
  (`wide`). The inline status stands after the label, so it never moves or resizes the control. An
  optional `below` line under the control holds occasional text buttons (`Use suggested`), so they
  come and go without moving anything above. The control gets the label's id for
  `aria-labelledby`.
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
    /** Inline status after the label. */
    status?: StatusMessage | null;
    /**
     * A switched-off track's rows: label, help and controls in --fg-3, the color of disabled
     * controls, while the controls stay usable.
     */
    dim?: boolean;
    /** The control takes the whole width under the label. */
    wide?: boolean;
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

  let { label, help, status = null, dim = false, wide = false, onediting, children, below, hidden = false, terms = [] }: Props = $props();
  const uid = $props.id();
  const id = `setting-row-${uid}`;
</script>

{#snippet marked(text: string)}
  {#each highlightParts(text, terms) as part, i (i)}{#if part.hit}<mark class="hit">{part.text}</mark>{:else}{part.text}{/if}{/each}
{/snippet}

<div class="row" class:dim class:wide {hidden}>
  <div class="label-cell">
    <div class="title">
      <span class="label name" {id}>{@render marked(label)}</span>
      <InlineStatus message={status} />
    </div>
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
    </div>
    {#if below}<div class="below">{@render below()}</div>{/if}
  </div>
</div>

<style>
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--set-line-gap-y) var(--set-col-gap);
    padding: var(--set-row-pad) 0;
  }

  .row.wide {
    flex-direction: column;
    align-items: stretch;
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

  .label-cell {
    display: flex;
    flex: 1 1 0;
    flex-direction: column;
    min-width: 0;
  }

  .wide .label-cell {
    flex: none;
  }

  /* The label, then the status; a long one goes under the label. */
  .title {
    position: relative;
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    column-gap: var(--set-line-gap-x);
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
    flex: none;
    flex-direction: column;
    align-items: flex-end;
    gap: var(--set-line-gap-y);
    min-width: 0;
    max-width: var(--set-control-max);
  }

  .wide .control {
    align-items: stretch;
    max-width: none;
  }

  .line {
    position: relative;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: var(--set-line-gap-y) var(--set-line-gap-x);
    min-height: var(--h-control);
    min-width: 0;
    max-width: 100%;
  }

  /* A list of chips ends at the right like every control. */
  .row:not(.wide) .line > :global([role='group']) {
    justify-content: inherit;
  }

  .wide .line,
  .wide .below {
    justify-content: flex-start;
  }

  /* No status: the empty live region takes no room (not even the gap before it), so it never
     wraps onto a line of its own. It stays rendered so a status appearing is announced. */
  .title > :global(.status:empty) {
    position: absolute;
  }

  .below {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    text-align: right;
    gap: var(--set-line-gap-y);
  }

  /* No button to show: no line, and no gap for it. */
  .below:empty {
    display: none;
  }

  /* A text button at the line's edge: its label, not its padding, lines up with the controls
     above (8.1). The hover background reaches past them. */
  .row:not(.wide) .below :global(.btn.ghost:last-child) {
    margin-right: calc(var(--btn-text-inset) * -1);
  }

  .wide .below {
    text-align: left;
  }

  .wide .below :global(.btn.ghost:first-child) {
    margin-left: calc(var(--btn-text-inset) * -1);
  }
</style>
