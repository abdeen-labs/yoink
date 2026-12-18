// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The icon set (docs/ui-spec.md section 2.4): 16 x 16 viewBox, 1.5 px stroke, round caps and
// joins, currentColor, no fills except `play`. Rendered by lib/ui/Icon.svelte.

export interface IconDef {
  /** Path data, drawn in order. */
  paths: readonly string[];
  /** Filled as well as stroked (only `play`). */
  filled?: boolean;
}

export const icons = {
  play: { paths: ['M5.25 3.5v9l7-4.5z'], filled: true },
  pause: { paths: ['M5.5 3.5v9', 'M10.5 3.5v9'] },
  'frame-back': { paths: ['M4.5 3.5v9', 'M11.5 4L7.5 8l4 4'] },
  'frame-forward': { paths: ['M11.5 3.5v9', 'M4.5 4l4 4-4 4'] },
  'to-in': { paths: ['M3.5 3v10', 'M13 8H6.5', 'M9.25 5.25L6.5 8l2.75 2.75'] },
  'to-out': { paths: ['M12.5 3v10', 'M3 8h6.5', 'M6.75 5.25L9.5 8l-2.75 2.75'] },
  loop: {
    paths: [
      'M2.5 8.5V7A2.5 2.5 0 0 1 5 4.5h8',
      'M11 2.5l2 2-2 2',
      'M13.5 7.5V9A2.5 2.5 0 0 1 11 11.5H3',
      'M5 9.5l-2 2 2 2',
    ],
  },
  'chevron-left': { paths: ['M10 3.5L5.5 8l4.5 4.5'] },
  'chevron-down': { paths: ['M4 6l4 4 4-4'] },
  search: { paths: ['M11.5 7a4.5 4.5 0 1 1-9 0a4.5 4.5 0 1 1 9 0z', 'M10.25 10.25l3.25 3.25'] },
  folder: {
    paths: ['M1.75 4.5a1 1 0 0 1 1-1h3.5l1.5 1.75h5.5a1 1 0 0 1 1 1v6.25a1 1 0 0 1-1 1H2.75a1 1 0 0 1-1-1z'],
  },
  export: {
    paths: ['M8 10V2.25', 'M5 5.25l3-3 3 3', 'M2.75 9v3.75a1 1 0 0 0 1 1h8.5a1 1 0 0 0 1-1V9'],
  },
  copy: {
    paths: [
      'M5.5 6.5a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-6a1 1 0 0 1-1-1z',
      'M10.5 3.25a1 1 0 0 0-1-.75h-6a1 1 0 0 0-1 1v6a1 1 0 0 0 .75 1',
    ],
  },
  trash: {
    paths: [
      'M2.5 4.5h11',
      'M6 4.5V3a.5.5 0 0 1 .5-.5h3a.5.5 0 0 1 .5.5v1.5',
      'M4 4.5l.7 8.1a1 1 0 0 0 1 .9h4.6a1 1 0 0 0 1-.9L12 4.5',
      'M6.75 7v4',
      'M9.25 7v4',
    ],
  },
  close: { paths: ['M4 4l8 8', 'M12 4l-8 8'] },
  check: { paths: ['M3 8.5l3.25 3.25L13 5'] },
  warning: { paths: ['M8 2.25l6.25 11H1.75z', 'M8 6.5v3', 'M8 11.5v.25'] },
  more: {
    paths: [
      'M2.75 8a.75.75 0 1 0 1.5 0a.75.75 0 1 0-1.5 0z',
      'M7.25 8a.75.75 0 1 0 1.5 0a.75.75 0 1 0-1.5 0z',
      'M11.75 8a.75.75 0 1 0 1.5 0a.75.75 0 1 0-1.5 0z',
    ],
  },
  plus: { paths: ['M8 3v10', 'M3 8h10'] },
} as const satisfies Record<string, IconDef>;

export type IconName = keyof typeof icons;

/** Every icon name, in the order of the spec. */
export const iconNames = Object.keys(icons) as IconName[];
