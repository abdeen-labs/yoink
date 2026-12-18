// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The game colour of ui-spec 2.1: every game gets one candy colour, used for the 8 px game dot
// only. Add up the UTF-16 code units of the game's name in lower case, take the remainder of
// dividing by 6, and use --candy-1 ... --candy-6 in that order (remainder 0 is --candy-1).
// `Desktop` and unknown use --fg-2. Pure, so Node tests it (game-color.test.ts).

export const CANDY_TOKENS = ['--candy-1', '--candy-2', '--candy-3', '--candy-4', '--candy-5', '--candy-6'] as const;

export type CandyToken = (typeof CANDY_TOKENS)[number];
export type GameColorToken = CandyToken | '--fg-2';

/** The name of the colour token for a game's dot, such as `'--candy-3'`, or `'--fg-2'`. */
export function gameColor(game: string | null | undefined): GameColorToken {
  if (game === null || game === undefined || game.trim() === '' || game === 'Desktop') return '--fg-2';
  // toLowerCase is locale-independent, so the colour is the same on every machine.
  const lower = game.toLowerCase();
  let sum = 0;
  for (let i = 0; i < lower.length; i++) sum += lower.charCodeAt(i);
  return CANDY_TOKENS[sum % CANDY_TOKENS.length] ?? '--fg-2';
}
