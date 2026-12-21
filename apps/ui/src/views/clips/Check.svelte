<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The round check of the library (ui-spec 5.2, 5.5): on a thumbnail it adds the clip to the
  selection or takes it out, on a day header it does that for the whole day. A 24 px circle;
  off, a 2 px ring (on a thumbnail over --dim, so it reads on any picture) and a faint check on
  hover; on, --accent with an --accent-ink check that pops in. A pointer shortcut: the keyboard
  selects with Space, Ctrl+Space, Shift and Ctrl+A, so the check is hidden from assistive tech
  and takes no focus. A double click on it never reaches the clip (it would open the editor).
-->
<script lang="ts">
  import '../../styles/tokens-clips.css';
  import Icon from '../../lib/ui/Icon.svelte';

  interface Props {
    on: boolean;
    /** Drawn on a thumbnail (a dimmed fill) rather than on the window background. */
    onThumb?: boolean;
    onclick: (e: MouseEvent) => void;
  }

  let { on, onThumb = false, onclick }: Props = $props();

  function click(e: MouseEvent) {
    e.stopPropagation();
    e.preventDefault();
    onclick(e);
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions (a pointer shortcut; the keys are the grid's) -->
<span
  class="check"
  class:on
  class:thumb={onThumb}
  aria-hidden="true"
  onclick={click}
  ondblclick={(e) => e.stopPropagation()}
>
  <Icon name="check" />
</span>

<style>
  .check {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: var(--clips-check);
    height: var(--clips-check);
    border-radius: var(--r-pill);
    box-shadow: inset 0 0 0 var(--clips-check-ring) var(--fg-2);
    color: transparent;
    cursor: pointer;
    transition:
      background-color var(--t-fast) var(--ease),
      box-shadow var(--t-fast) var(--ease),
      color var(--t-fast) var(--ease);
  }

  .check.thumb {
    background: var(--dim);
    box-shadow: inset 0 0 0 var(--clips-check-ring) var(--fg-0);
  }

  .check:hover {
    color: var(--fg-1);
    box-shadow: inset 0 0 0 var(--clips-check-ring) var(--fg-0);
  }

  .check.on {
    background: var(--accent);
    box-shadow: none;
    color: var(--accent-ink);
  }

  .check.on :global(.icon) {
    animation: pop var(--t-fast) var(--ease-spring);
  }

  @keyframes pop {
    from {
      transform: scale(var(--clips-check-pop));
    }
  }
</style>
