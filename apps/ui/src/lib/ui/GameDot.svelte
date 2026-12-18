<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The game dot (ui-spec 2.1, 5.2): an 8 px circle in the game's candy colour (lib/game-color.ts);
  `Desktop` and unknown are --fg-2. Decoration: the game's name is in the text beside it.
-->
<script lang="ts">
  import '../../styles/tokens-clips.css';
  import { gameColor } from '../game-color';

  interface Props {
    /** The game's name; `null` for the desktop. */
    game: string | null;
  }

  let { game }: Props = $props();
  const color = $derived(`var(${gameColor(game)})`);
</script>

<span class="dot" aria-hidden="true" style:background-color={color}></span>

<style>
  .dot {
    display: inline-block;
    flex: none;
    width: var(--clips-game-dot);
    height: var(--clips-game-dot);
    border-radius: var(--r-pill);
  }
</style>
