// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Splitting a Windows path for a one-line middle ellipsis (PathText): the root always shows,
// then as much of the middle as fits, then `\` and the last name. Pure, so Node tests it.

export interface PathParts {
  /** `D:\`, `\\server\share\`, `\`, or '' for a relative path. */
  root: string;
  /** The folders between the root and the last name, without separators at either end. */
  middle: string;
  /** The last name (no trailing separator); '' for a root alone. */
  last: string;
}

const SEP = /[\\/]/;

export function pathParts(path: string): PathParts {
  let root = '';
  let rest = path;
  const unc = /^([\\/]{2}[^\\/]+[\\/][^\\/]+)([\\/]|$)/.exec(path);
  const drive = /^([A-Za-z]:)([\\/]|$)/.exec(path);
  if (unc) {
    root = `${unc[1]}\\`;
    rest = path.slice(unc[0].length);
  } else if (drive) {
    root = `${drive[1]}\\`;
    rest = path.slice(drive[0].length);
  } else if (SEP.test(path[0] ?? '')) {
    root = '\\';
    rest = path.slice(1);
  }
  const names = rest.split(SEP).filter((n) => n !== '');
  const last = names.pop() ?? '';
  return { root, middle: names.join('\\'), last };
}
