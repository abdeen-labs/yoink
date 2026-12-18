<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- TODO(T5.6): replace with lib/ui/GameDot.svelte -->
<!-- The game dot (ui-spec 2.1): an 8 px circle in the game's candy colour. The sum of the UTF-16
     code units of the name in lower case, modulo 6, picks --candy-1 … --candy-6 (0 is
     --candy-1); `Desktop` and unknown games use --fg-2. Decoration: the title says the game. -->
<script lang="ts" module>
  /** The colour token of a game's dot. */
  export function gameDotColour(game: string | null): string {
    if (!game || game.toLowerCase() === 'desktop') return 'var(--fg-2)';
    const name = game.toLowerCase();
    let sum = 0;
    for (let i = 0; i < name.length; i++) sum += name.charCodeAt(i);
    return `var(--candy-${(sum % 6) + 1})`;
  }
</script>

<script lang="ts">
  interface Props {
    game: string | null;
  }

  let { game }: Props = $props();
</script>

<span class="dot" style:background={gameDotColour(game)} aria-hidden="true"></span>

<style>
  .dot {
    display: inline-block;
    width: var(--ed-game-dot);
    height: var(--ed-game-dot);
    border-radius: var(--r-pill);
    flex: none;
  }
</style>
