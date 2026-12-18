<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A sticker (ui-spec 3, "Sticker"): a tiny loud pill, --bg-0 text on a candy colour, turned a few
  degrees. Only on export tiles (ui-spec 7), which place it. Its words are part of the tile's
  accessible name; the turn is decoration.
-->
<script lang="ts">
  interface Props {
    text: string;
    /** A candy colour token, such as `var(--candy-1)`. */
    color: string;
    /** The turn, an angle token such as `var(--sticker-discord-turn)`. */
    turn?: string | undefined;
  }

  let { text, color, turn }: Props = $props();
</script>

<span class="sticker micro" style:--sticker-bg={color} style:--sticker-turn={turn}>{text}</span>

<style>
  .sticker {
    display: inline-flex;
    align-items: center;
    height: var(--sticker-h);
    padding: 0 var(--sticker-pad);
    border-radius: var(--r-pill);
    background: var(--sticker-bg);
    color: var(--bg-0);
    white-space: nowrap;
    transform: rotate(var(--sticker-turn, 0deg));
  }
</style>
