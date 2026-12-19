// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// A game in exclusive fullscreen that keeps its picture from Windows (D-59): the recorder lets go
// of the screen and records sound only. The text the window shows about it lives here once (the
// status, the clip badge, the editor notice, the settings row and the card with the fix steps), with the small
// decisions around it. Pure, so the unit tests can hold every line.

import type { ClipEntry, RecorderStatus } from './api/types';

/** The status warning sent while the recorder records sound only. */
export const PICTURE_HIDDEN = 'picture_hidden';

/** True while the recorder records sound only because a game has the screen to itself. */
export function pictureHidden(status: RecorderStatus | null | undefined): boolean {
  return status?.state === 'buffering' && (status.warnings ?? []).includes(PICTURE_HIDDEN);
}

/** The top bar's word while the picture is hidden. */
export const SOUND_ONLY_WORD = 'Sound only';

/** The popover's sentence while the picture is hidden, with the game's name when known. */
export function soundOnlySentence(game: string | null | undefined): string {
  const who = game?.trim() ? game.trim() : 'A game';
  return `Recording sound only. ${who} has the screen to itself, so there is no picture to record.`;
}

/** The clip badge is shown for a readable clip whose picture froze somewhere. */
export function showFrozenBadge(clip: Pick<ClipEntry, 'readable' | 'picture_frozen'>): boolean {
  return clip.readable && clip.picture_frozen === true;
}

/** The badge's words. */
export const FROZEN_BADGE = 'Frozen picture';

/** The badge's tooltip. */
export const FROZEN_BADGE_TIP =
  'A game had the screen to itself for part of this clip, so the picture stands still there while the sound goes on.';

/** The editor's notice on such a clip. */
export const FROZEN_NOTICE =
  'The picture stands still in part of this clip: a game had the screen to itself, so only its sound was recorded.';

/** The words of the button that opens the card with the steps, and the card's title. */
export const FIX_ACTION = 'How to fix';
export const FIX_TITLE = 'Fullscreen games';

/** The settings row. */
export const SETTINGS_LABEL = 'Fullscreen games';
export const SETTINGS_HELP = "If a game's picture freezes or its mouse pointer disappears in fullscreen.";
export const SETTINGS_KEYWORDS: readonly string[] = [
  'fullscreen',
  'exclusive',
  'frozen',
  'freeze',
  'cursor',
  'pointer',
  'borderless',
  'OpenGL',
  'NVIDIA',
  'AMD',
];

/** What is happening, two sentences. */
export const FIX_WHAT: readonly string[] = [
  'Some games in real fullscreen send their picture straight to the display, around Windows, so Yoink gets no picture.',
  "Holding on to the screen then would also hide the game's mouse pointer, so Yoink lets go and records sound only until the game leaves fullscreen.",
];

/** What to try, in order. */
export const FIX_STEPS: readonly string[] = [
  "In the game's own settings, switch to borderless or windowed fullscreen. In Geometry Dash, turn on both Borderless and Borderless Fix.",
  'With an NVIDIA card: in NVIDIA Control Panel, open Manage 3D settings, then Program Settings, choose the game and set "Vulkan/OpenGL present method" to "Prefer layered on DXGI Swapchain". Then restart the game.',
  'With an AMD card: in AMD Software, open Gaming, then the game\'s graphics settings, and turn on "OpenGL Triple Buffering". Then restart the game.',
  'If "Disable fullscreen optimizations" is turned on for the game (in the Properties of its .exe, under Compatibility), turn it off.',
];

/** The caution under the steps. */
export const FIX_CAUTION = 'These do not help with every game, and the driver settings can cost a little smoothness in some.';
