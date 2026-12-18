// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Checks of path-parts.ts, run by `npm run check` with Node's type stripping.

import { pathParts } from './path-parts.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

const p = (root: string, middle: string, last: string) => ({ root, middle, last });

eq(pathParts('D:\\'), p('D:\\', '', ''), 'root only');
eq(pathParts('D:'), p('D:\\', '', ''), 'drive without separator');
eq(pathParts('D:\\Clips'), p('D:\\', '', 'Clips'), 'one component');
eq(pathParts('D:\\Clips\\'), p('D:\\', '', 'Clips'), 'trailing separator');
eq(
  pathParts('D:\\Recordings\\Captured on the living room PC\\Yoink replay clips'),
  p('D:\\', 'Recordings\\Captured on the living room PC', 'Yoink replay clips'),
  'long path',
);
eq(pathParts('C:/Users/me/Videos/'), p('C:\\', 'Users\\me', 'Videos'), 'forward slashes');
eq(pathParts('\\\\server\\share\\'), p('\\\\server\\share\\', '', ''), 'UNC root only');
eq(pathParts('\\\\server\\share'), p('\\\\server\\share\\', '', ''), 'UNC root without separator');
eq(pathParts('\\\\nas\\media\\Yoink\\Exports'), p('\\\\nas\\media\\', 'Yoink', 'Exports'), 'UNC path');
eq(pathParts('\\Temp\\x'), p('\\', 'Temp', 'x'), 'rooted without drive');
eq(pathParts('clips'), p('', '', 'clips'), 'relative name');
eq(pathParts(''), p('', '', ''), 'empty');

console.log(`path-parts: ${checks} checks passed`);
