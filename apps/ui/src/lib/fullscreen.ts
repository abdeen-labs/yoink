// SPDX-License-Identifier: MPL-2.0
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

/** The top bar's label while video capture is paused for exclusive fullscreen. */
export const SOUND_ONLY_WORD = 'Audio only';

/** The popover's status message while video capture is paused, naming the game when known. */
export function soundOnlySentence(game: string | null | undefined): string {
  const who = game?.trim() ? game.trim() : 'A game';
  return `Recording audio only. ${who} is using exclusive fullscreen, so video cannot be captured.`;
}

/** The clip badge is shown for a readable clip whose picture froze somewhere. */
export function showFrozenBadge(clip: Pick<ClipEntry, 'readable' | 'picture_frozen'>): boolean {
  return clip.readable && clip.picture_frozen === true;
}

/** The badge's label. */
export const FROZEN_BADGE = 'Frozen video';

/** The badge's tooltip. */
export const FROZEN_BADGE_TIP =
  'A game used exclusive fullscreen during part of this clip, so the video froze while audio kept recording.';

/** The editor's notice on such a clip. */
export const FROZEN_NOTICE =
  'Video is frozen in part of this clip because a game used exclusive fullscreen. Audio was still recorded.';

/** The button label that opens the troubleshooting dialog, and the dialog title. */
export const FIX_ACTION = 'How to fix';
export const FIX_TITLE = 'Fullscreen games';

/** The settings row. */
export const SETTINGS_LABEL = 'Fullscreen games';
export const SETTINGS_HELP = 'Fix frozen video or a missing cursor in fullscreen games.';
export const SETTINGS_KEYWORDS: readonly string[] = [
  'fullscreen',
  'exclusive',
  'frozen',
  'freeze',
  'video',
  'audio',
  'cursor',
  'pointer',
  'mouse',
  'borderless',
  'OpenGL',
  'NVIDIA',
  'AMD',
];

/** Explanation shown above the troubleshooting steps. */
export const FIX_WHAT: readonly string[] = [
  'Some games in exclusive fullscreen bypass Windows display capture, so Yoink cannot record video.',
  'Continuing capture can hide the in-game cursor, so Yoink records audio only until the game exits exclusive fullscreen.',
];

/** Troubleshooting steps, in order. */
export const FIX_STEPS: readonly string[] = [
  'Switch the game to borderless or windowed fullscreen in its video settings, and enable Borderless Fix if the game has it.',
  'NVIDIA GPUs: Open NVIDIA Control Panel, go to Manage 3D settings → Program Settings, select the game, set "Vulkan/OpenGL present method" to "Prefer layered on DXGI Swapchain", and restart the game.',
  'AMD GPUs: Open AMD Software, go to Gaming → select the game, enable "OpenGL Triple Buffering", and restart the game.',
  'In the game .exe Properties under Compatibility, uncheck "Disable fullscreen optimizations" if it is enabled.',
];

/** Note shown below the steps. */
export const FIX_CAUTION = 'Not every game responds to these workarounds, and driver overrides can slightly affect frame pacing.';
