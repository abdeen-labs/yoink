// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// The icon set (docs/ui-spec.md section 2.4): 16 x 16 viewBox, 2 px stroke, round caps and
// joins, currentColor, no fills except `play` and `sparkle`. Drawn for this project so that the
// 2 px stroke stays open at 16 px (no detail closer than 2 units). Rendered by lib/ui/Icon.svelte.

export interface IconDef {
  /** Path data, drawn in order. */
  paths: readonly string[];
  /** Filled as well as stroked (only `play` and `sparkle`). */
  filled?: boolean;
}

export const icons = {
  play: { paths: ['M5.25 3.75v8.5L12 8z'], filled: true },
  pause: { paths: ['M5.5 3.5v9', 'M10.5 3.5v9'] },
  'frame-back': { paths: ['M4 3.5v9', 'M11.5 4L7.5 8l4 4'] },
  'frame-forward': { paths: ['M12 3.5v9', 'M4.5 4l4 4-4 4'] },
  'to-in': { paths: ['M3 3v10', 'M13 8H7', 'M9.75 5L6.75 8l3 3'] },
  'to-out': { paths: ['M13 3v10', 'M3 8h6', 'M6.25 5l3 3-3 3'] },
  loop: {
    paths: ['M2.5 8.5V7.5a3 3 0 0 1 3-3h7.5', 'M10.75 2.25L13 4.5l-2.25 2.25', 'M13.5 7.5v1a3 3 0 0 1-3 3H3', 'M5.25 9.25L3 11.5l2.25 2.25'],
  },
  // Two corners that cross: the frame a picture is cut to (6.1).
  crop: { paths: ['M4.5 1.75v8.75a1 1 0 0 0 1 1h8.75', 'M1.75 4.5h8.75a1 1 0 0 1 1 1v8.75'] },
  'chevron-left': { paths: ['M10 3.5L5.5 8l4.5 4.5'] },
  'chevron-down': { paths: ['M3.75 6l4.25 4.25L12.25 6'] },
  search: { paths: ['M11 7a4 4 0 1 1-8 0a4 4 0 1 1 8 0z', 'M10.25 10.25l3.25 3.25'] },
  folder: {
    paths: ['M2 4.75a1.25 1.25 0 0 1 1.25-1.25h3l1.5 1.75h5a1.25 1.25 0 0 1 1.25 1.25v5.25a1.25 1.25 0 0 1-1.25 1.25h-9.5A1.25 1.25 0 0 1 2 11.75z'],
  },
  export: {
    paths: ['M8 9.5V2.5', 'M5 5.25l3-3 3 3', 'M2.75 9v3.25a1.25 1.25 0 0 0 1.25 1.25h8a1.25 1.25 0 0 0 1.25-1.25V9'],
  },
  // A paper plane: sending a clip to a chat (5.6).
  share: { paths: ['M13.5 2.5L2.5 6.5l4.75 2.25L9.5 13.5z', 'M13.5 2.5L7.25 8.75'] },
  // An arrow into a tray: the trim goes into the clip (6.3).
  save: {
    paths: ['M8 2.5v7', 'M5 6.75l3 3 3-3', 'M2.75 9v3.25a1.25 1.25 0 0 0 1.25 1.25h8a1.25 1.25 0 0 0 1.25-1.25V9'],
  },
  copy: {
    paths: [
      'M6 7a1 1 0 0 1 1-1h5.5a1 1 0 0 1 1 1v5.5a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1z',
      'M10 3.5a1 1 0 0 0-1-1H3.5a1 1 0 0 0-1 1V9a1 1 0 0 0 1 1',
    ],
  },
  trash: {
    paths: ['M2.75 4.5h10.5', 'M6 4.5V3.25a.75.75 0 0 1 .75-.75h2.5a.75.75 0 0 1 .75.75V4.5', 'M4.25 4.5l.6 8.1a1 1 0 0 0 1 .9h4.3a1 1 0 0 0 1-.9l.6-8.1'],
  },
  close: { paths: ['M4.25 4.25l7.5 7.5', 'M11.75 4.25l-7.5 7.5'] },
  // 4.2 Window controls: a line, a rounded square, and that square smaller with a second one
  // behind it (drawn like `copy`, the other way round).
  minimize: { paths: ['M3.75 8h8.5'] },
  maximize: { paths: ['M3.5 4.5a1 1 0 0 1 1-1h7a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-7a1 1 0 0 1-1-1z'] },
  restore: {
    paths: [
      'M2.5 7a1 1 0 0 1 1-1H9a1 1 0 0 1 1 1v5.5a1 1 0 0 1-1 1H3.5a1 1 0 0 1-1-1z',
      'M6 3.5a1 1 0 0 1 1-1h5.5a1 1 0 0 1 1 1V9a1 1 0 0 1-1 1',
    ],
  },
  check: { paths: ['M3.25 8.5l3 3L12.75 5'] },
  warning: { paths: ['M8 2.75l5.75 10H2.25z', 'M8 6.75v2.5', 'M8 11.5v.01'] },
  more: { paths: ['M3 8h.01', 'M8 8h.01', 'M13 8h.01'] },
  plus: { paths: ['M8 3.25v9.5', 'M3.25 8h9.5'] },
  // The sparkle (docs/design/spark.svg) scaled from its 24-unit box to 16 units.
  sparkle: { paths: ['M8 1.67Q9.55 6.45 14.33 8Q9.55 9.55 8 14.33Q6.45 9.55 1.67 8Q6.45 6.45 8 1.67Z'], filled: true },
  gamepad: {
    paths: [
      'M5 4.25h6a3 3 0 0 1 2.95 2.45l.55 2.95a1.6 1.6 0 0 1-2.75 1.4L10.5 9.75h-5l-1.25 1.3a1.6 1.6 0 0 1-2.75-1.4l.55-2.95A3 3 0 0 1 5 4.25z',
      'M4.5 7h2',
      'M11 7h.01',
    ],
  },
  headset: {
    paths: [
      'M2.75 10V8a5.25 5.25 0 0 1 10.5 0v2',
      'M2.75 9.5h1.5v3.5h-.5a1 1 0 0 1-1-1z',
      'M13.25 9.5h-1.5v3.5h.5a1 1 0 0 0 1-1z',
    ],
  },
  // Settings, one per section (8).
  record: { paths: ['M8 2.25a5.75 5.75 0 1 1 0 11.5a5.75 5.75 0 1 1 0-11.5z', 'M7.25 8a.75.75 0 1 0 1.5 0a.75.75 0 1 0-1.5 0z'] },
  camera: {
    paths: [
      'M1.75 5.25a1.25 1.25 0 0 1 1.25-1.25h5.5a1.25 1.25 0 0 1 1.25 1.25v5.5a1.25 1.25 0 0 1-1.25 1.25H3a1.25 1.25 0 0 1-1.25-1.25z',
      'M9.75 7.5l4.5-2.25v5.5L9.75 8.5',
    ],
  },
  speaker: { paths: ['M2.25 6.25v3.5h2.25l3.25 2.75v-9L4.5 6.25z', 'M10.5 6a2.75 2.75 0 0 1 0 4', 'M12.5 3.75a6 6 0 0 1 0 8.5'] },
  sliders: { paths: ['M2.25 5h5', 'M11.75 5h2', 'M7.75 5a2 2 0 1 0 4 0a2 2 0 1 0-4 0z', 'M2.25 11h2', 'M8.75 11h5', 'M4.25 11a2 2 0 1 0 4 0a2 2 0 1 0-4 0z'] },
  gauge: { paths: ['M2.5 11.75a5.75 5.75 0 1 1 11 0', 'M8 10.5l2.25-3.75'] },
  info: { paths: ['M8 2.25a5.75 5.75 0 1 1 0 11.5a5.75 5.75 0 1 1 0-11.5z', 'M8 7.75v3', 'M8 5.25v.01'] },
  mic: { paths: ['M6 4a2 2 0 0 1 4 0v3.5a2 2 0 0 1-4 0z', 'M3.5 7.5a4.5 4.5 0 0 0 9 0', 'M8 12v2'] },
} as const satisfies Record<string, IconDef>;

export type IconName = keyof typeof icons;

/** Every icon name, in the order of the spec. */
export const iconNames = Object.keys(icons) as IconName[];
