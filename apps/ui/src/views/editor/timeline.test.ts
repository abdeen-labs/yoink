// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Checks of the pointer arithmetic in timeline.ts (scrubbing, ui-spec 6.2), run with Node's type
// stripping: `node src/views/editor/timeline.test.ts`.

import { timeAtX } from './timeline.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

// A 6 s clip on a 600 px axis: 100 px a second.
eq(timeAtX(0, 0, 100, 6), 0, 'the start of the axis is the start of the clip');
eq(timeAtX(300, 0, 100, 6), 3, 'halfway along the axis is halfway in the clip');
eq(timeAtX(150, 0, 100, 6), 1.5, 'a quarter');
eq(timeAtX(600, 0, 100, 6), 6, 'the end of the axis is the end of the clip');

// The well's inset strips and anywhere outside the well while the button is held.
eq(timeAtX(-14, 0, 100, 6), 0, 'left of the axis is the start');
eq(timeAtX(-5000, 0, 100, 6), 0, 'far left of the well is the start');
eq(timeAtX(614, 0, 100, 6), 6, 'right of the axis is the end');
eq(timeAtX(1e6, 0, 100, 6), 6, 'far right of the well is the end');

// Zoomed in and scrolled: the axis shows [2, 3] at 600 px a second.
eq(timeAtX(300, 2, 600, 6), 2.5, 'zoomed: the view start counts');
eq(timeAtX(-100, 2, 600, 6), 2 - 100 / 600, 'zoomed: left of the axis is before the view, still in the clip');
eq(timeAtX(-5000, 2, 600, 6), 0, 'zoomed: never before the clip');

// Degenerate input never gives a time outside the clip.
eq(timeAtX(100, 0, 0, 6), 0, 'no scale yet');
eq(timeAtX(Number.NaN, 1, 100, 6), 1, 'no position');
eq(timeAtX(100, 0, 100, 0), 0, 'no clip');
eq(timeAtX(100, 0, 100, -1), 0, 'a negative duration');

console.log(`timeline: ${checks} checks passed`);
