// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// Checks of fullscreen.ts, run by `npm run check` with Node's type stripping.

import type { RecorderStatus } from './api/types';
import {
  SETTINGS_HELP,
  SETTINGS_KEYWORDS,
  SETTINGS_LABEL,
  pictureHidden,
  showFrozenBadge,
  soundOnlySentence,
} from './fullscreen.ts';
import { matchesAll, searchTerms } from './settings-search.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

function status(state: RecorderStatus['state'], warnings: string[]): RecorderStatus {
  return { state, warnings } as unknown as RecorderStatus;
}

// The status: only while recording with the warning.
eq(pictureHidden(null), false, 'no status');
eq(pictureHidden(undefined), false, 'unknown status');
eq(pictureHidden(status('buffering', [])), false, 'recording with the picture');
eq(pictureHidden(status('buffering', ['picture_hidden'])), true, 'sound only');
eq(pictureHidden(status('buffering', ['hotkey_unregistered', 'picture_hidden'])), true, 'with another warning');
eq(pictureHidden(status('paused', ['picture_hidden'])), false, 'a leftover warning while paused');
eq(pictureHidden(status('error', ['picture_hidden'])), false, 'a leftover warning in an error');

// The popover's sentence names the game when it is known.
eq(
  soundOnlySentence('Geometry Dash'),
  'Recording audio only. Geometry Dash is using exclusive fullscreen, so video cannot be captured.',
  'with a game',
);
eq(
  soundOnlySentence(null),
  'Recording audio only. A game is using exclusive fullscreen, so video cannot be captured.',
  'without a game',
);
eq(soundOnlySentence('   '), soundOnlySentence(null), 'a blank name is no name');

// The badge: readable clips with the flag only; older clips have no flag.
eq(showFrozenBadge({ readable: true, picture_frozen: true }), true, 'a frozen clip');
eq(showFrozenBadge({ readable: true, picture_frozen: false }), false, 'a clip with its picture');
eq(showFrozenBadge({ readable: false, picture_frozen: true }), false, 'an unreadable file');
eq(showFrozenBadge({ readable: true } as never), false, 'a clip listed before the flag existed');

// The settings row is found by the words people use for the problem.
const rowTexts = ['Recording', SETTINGS_LABEL, SETTINGS_HELP, ...SETTINGS_KEYWORDS];
for (const q of [
  'fullscreen',
  'exclusive',
  'frozen',
  'freeze',
  'cursor',
  'pointer',
  'borderless',
  'opengl',
  'nvidia',
  'amd',
  'mouse pointer',
  'fullscreen games',
]) {
  eq(matchesAll(searchTerms(q), rowTexts), true, `the row is found by "${q}"`);
}
eq(matchesAll(searchTerms('bitrate'), rowTexts), false, 'not by an unrelated word');

console.log(`fullscreen: ${checks} checks passed`);
