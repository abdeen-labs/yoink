// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Checks of settings-search.ts, run by `npm run check` with Node's type stripping.

import { highlightParts, matchesAll, resultsText, searchTerms } from './settings-search.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

// Terms: split on any white space, lower-cased, no empty terms.
eq(searchTerms(''), [], 'empty query');
eq(searchTerms('   '), [], 'blank query');
eq(searchTerms('Bitrate'), ['bitrate'], 'one word');
eq(searchTerms('  Mic \t GAIN\n'), ['mic', 'gain'], 'white space of any kind');
eq(searchTerms('1440p'), ['1440p'], 'digits stay');

// Matching: every term somewhere, ignoring case.
const gain = ['Audio', 'Mic', 'Gain', undefined, 'dB', 'volume'];
eq(matchesAll([], gain), true, 'no terms match everything');
eq(matchesAll(['gain'], gain), true, 'the label');
eq(matchesAll(['vbr'], ['Rate control', 'VBR', 'CBR']), true, 'case of the text does not matter');
eq(matchesAll(['mic', 'gain'], gain), true, 'two terms in two texts (AND)');
eq(matchesAll(['mic', 'bitrate'], gain), false, 'one term missing fails');
eq(matchesAll(['aud'], gain), true, 'a part of a word');
eq(matchesAll(['volume'], gain), true, 'a keyword');
eq(matchesAll(['micgain'], gain), false, 'terms do not run across texts');
eq(matchesAll(['x'], []), false, 'nothing to search');
eq(matchesAll(['x'], [null, '', undefined]), false, 'only empty texts');
eq(matchesAll(['glint'], ['General', 'Save sound', 'Off', 'Glint', 'Bloop', 'Marimba']), true, 'option words');

// Highlighting: the parts put together are the text, hits marked.
eq(highlightParts('', ['a']), [], 'empty text');
eq(highlightParts('Bitrate', []), [{ text: 'Bitrate', hit: false }], 'no terms');
eq(highlightParts('Bitrate', ['zzz']), [{ text: 'Bitrate', hit: false }], 'no hit');
eq(
  highlightParts('Audio bitrate', ['bit']),
  [
    { text: 'Audio ', hit: false },
    { text: 'bit', hit: true },
    { text: 'rate', hit: false },
  ],
  'a hit in the middle keeps the original case',
);
eq(highlightParts('Gain', ['gain']), [{ text: 'Gain', hit: true }], 'the whole text');
eq(
  highlightParts('Never a game', ['game', 'a']),
  [
    { text: 'Never ', hit: false },
    { text: 'a', hit: true },
    { text: ' ', hit: false },
    { text: 'game', hit: true },
  ],
  'every place of every term',
);
eq(highlightParts('Replay', ['rep', 'epl']), [{ text: 'Repl', hit: true }, { text: 'ay', hit: false }], 'overlapping hits join');
eq(highlightParts('abab', ['ab']), [{ text: 'abab', hit: true }], 'touching hits join');
eq(highlightParts('aaa', ['aa']).map((p) => p.text).join(''), 'aaa', 'repeated letters keep the text');

// Announcements.
eq(resultsText(0), 'No settings match', 'none');
eq(resultsText(1), '1 setting', 'one');
eq(resultsText(3), '3 settings', 'several');

console.log(`settings-search: ${checks} checks passed`);
