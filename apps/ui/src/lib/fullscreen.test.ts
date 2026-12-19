// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Checks of fullscreen.ts, run by `npm run check` with Node's type stripping.

import type { RecorderStatus } from './api/types';
import {
  FIX_CAUTION,
  FIX_STEPS,
  FIX_WHAT,
  FROZEN_BADGE,
  FROZEN_BADGE_TIP,
  FROZEN_NOTICE,
  SETTINGS_HELP,
  SETTINGS_KEYWORDS,
  SETTINGS_LABEL,
  SOUND_ONLY_WORD,
  fixToggleLabel,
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
eq(SOUND_ONLY_WORD, 'Sound only', 'the top bar word');

// The popover's sentence names the game when it is known.
eq(
  soundOnlySentence('Geometry Dash'),
  'Recording sound only. Geometry Dash has the screen to itself, so there is no picture to record.',
  'with a game',
);
eq(
  soundOnlySentence(null),
  'Recording sound only. A game has the screen to itself, so there is no picture to record.',
  'without a game',
);
eq(soundOnlySentence('   '), soundOnlySentence(null), 'a blank name is no name');

// The badge: readable clips with the flag only; older clips have no flag.
eq(showFrozenBadge({ readable: true, picture_frozen: true }), true, 'a frozen clip');
eq(showFrozenBadge({ readable: true, picture_frozen: false }), false, 'a clip with its picture');
eq(showFrozenBadge({ readable: false, picture_frozen: true }), false, 'an unreadable file');
eq(showFrozenBadge({ readable: true } as never), false, 'a clip listed before the flag existed');
eq(FROZEN_BADGE, 'Frozen picture', 'the badge');

// The steps control.
eq(fixToggleLabel(false), 'How to fix', 'closed');
eq(fixToggleLabel(true), 'Hide steps', 'open');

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

// The fix text: two sentences, four steps in their order, a caution; no promise, no links, and
// none of the words the window never uses (AMD's setting keeps its own name, which the user has
// to find in AMD Software).
eq(FIX_WHAT.length, 2, 'what is happening: two sentences');
eq(FIX_STEPS.length, 4, 'four steps');
eq(FIX_STEPS[0]!.startsWith("In the game's own settings, switch to borderless"), true, 'step 1: borderless');
eq(FIX_STEPS[0]!.includes('Borderless Fix'), true, 'step 1: Geometry Dash');
eq(FIX_STEPS[1]!.startsWith('With an NVIDIA card'), true, 'step 2: NVIDIA');
eq(FIX_STEPS[1]!.includes('"Prefer layered on DXGI Swapchain"'), true, 'step 2: the setting');
eq(FIX_STEPS[2]!.startsWith('With an AMD card'), true, 'step 3: AMD');
eq(FIX_STEPS[2]!.includes('"OpenGL Triple Buffering"'), true, 'step 3: the setting');
eq(FIX_STEPS[3]!.includes('"Disable fullscreen optimizations"'), true, 'step 4: compatibility');
const all = [...FIX_WHAT, ...FIX_STEPS, FIX_CAUTION, FROZEN_BADGE_TIP, FROZEN_NOTICE, SETTINGS_HELP]
  .join(' ')
  .replace('"OpenGL Triple Buffering"', '');
for (const word of ['buffer', 'guarantee', 'always works', 'http', 'www.']) {
  eq(all.toLowerCase().includes(word), false, `no "${word}"`);
}

console.log(`fullscreen: ${checks} checks passed`);
