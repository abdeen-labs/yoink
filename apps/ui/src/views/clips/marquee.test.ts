// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// Checked table of marquee-box.ts, run by `npm run check` with Node's built-in type stripping
// (`node src/views/clips/marquee.test.ts`). Exits with an error at the first mismatch.

import { boxBetween, isDrag, overlaps, scrollSpeed } from './marquee-box.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

const at = (x: number, y: number) => ({ x, y });

eq(isDrag(at(10, 10), at(13, 13), 5), false, 'a shaky click is no drag');
eq(isDrag(at(10, 10), at(10, 5), 5), true, 'a drag');

const box = { left: 10, top: 20, right: 100, bottom: 200 };
eq(boxBetween(at(10, 20), at(100, 200), 500, 500), box, 'down and right');
eq(boxBetween(at(100, 200), at(10, 20), 500, 500), box, 'up and left');
eq(boxBetween(at(50, 50), at(-40, 900), 500, 600), { left: 0, top: 50, right: 50, bottom: 600 }, 'kept inside the content');

eq(overlaps(box, { left: 90, top: 190, right: 300, bottom: 300 }), true, 'a corner is enough');
eq(overlaps(box, { left: 100, top: 20, right: 300, bottom: 200 }), false, 'touching edges is not');
eq(overlaps(box, { left: 0, top: 0, right: 500, bottom: 500 }), true, 'inside');

eq(scrollSpeed(300, 100, 500, 40, 900), 0, 'the middle does not scroll');
eq(scrollSpeed(480, 100, 500, 40, 900), 450, 'half way into the lower edge');
eq(scrollSpeed(100, 100, 500, 40, 900), -900, 'at the top');
eq(scrollSpeed(9000, 100, 500, 40, 900), 900, 'far below the window');

console.log(`marquee-box.ts: ${checks} checks passed`);
