// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Checks of game-color.ts, run by `npm run check` with Node's type stripping. The expected
// values are worked out by hand from the rule in ui-spec 2.1.

import { gameColor } from './game-color.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

// Desktop and unknown.
eq(gameColor(null), '--fg-2', 'no game');
eq(gameColor(undefined), '--fg-2', 'undefined');
eq(gameColor(''), '--fg-2', 'empty name');
eq(gameColor('   '), '--fg-2', 'blank name');
eq(gameColor('Desktop'), '--fg-2', 'Desktop');

// One letter: the code unit itself. f 102 % 6 = 0, a 97 % 6 = 1, b 98 % 6 = 2, c 99 % 6 = 3,
// d 100 % 6 = 4, k 107 % 6 = 5.
eq(gameColor('f'), '--candy-1', 'remainder 0 is the first candy');
eq(gameColor('a'), '--candy-2', 'remainder 1');
eq(gameColor('b'), '--candy-3', 'remainder 2');
eq(gameColor('c'), '--candy-4', 'remainder 3');
eq(gameColor('d'), '--candy-5', 'remainder 4');
eq(gameColor('k'), '--candy-6', 'remainder 5');

// Lower case first: A is 65 but counts as a (97).
eq(gameColor('A'), gameColor('a'), 'upper case counts as lower case');
eq(gameColor('VALORANT'), gameColor('valorant'), 'whole name lowered');

// v118 a97 l108 o111 r114 a97 n110 t116 = 871; 871 % 6 = 1.
eq(gameColor('Valorant'), '--candy-2', 'Valorant');
// c99 s115 = 214, space 32, 2 50: "cs 2" = 99 + 115 + 32 + 50 = 296; 296 % 6 = 2.
eq(gameColor('CS 2'), '--candy-3', 'spaces and digits count');
// Only an exact `Desktop` is the desktop; a game may contain the word.
// d100 e101 s115 k107 t116 o111 p112 = 762, space 32, 2 50: 844; 844 % 6 = 4.
eq(gameColor('Desktop 2'), '--candy-5', 'a game named like the desktop');
// UTF-16 code units, not code points: é is 233 (% 6 = 5); a character outside the BMP counts
// as its two surrogates, 0xD83C + 0xDFAE = 55356 + 57262 = 112618; 112618 % 6 = 4.
eq(gameColor('É'), '--candy-6', 'accented letter lowered');
eq(gameColor('\u{1F3AE}'), '--candy-5', 'surrogate pair');

console.log(`game-color: ${checks} checks passed`);
