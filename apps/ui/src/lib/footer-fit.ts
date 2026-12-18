// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The editor footer's hints (ui-spec 6.2) are secondary: they drop out, last first, before they
// would touch the selection text on the left or the size on the right.

export interface FooterFit {
  /** The footer's content width (inside its padding). */
  width: number;
  /** Width of the selection text (left). */
  left: number;
  /** Width of the size estimate (right). */
  right: number;
  /** Natural widths of the hint groups, in order. */
  hints: number[];
  /** Space between two shown hint groups. */
  hintGap: number;
  /** The least space between the hints and either neighbour. */
  minGap: number;
}

/** How many hint groups (from the first) fit centred between the left and right groups. */
export function hintsThatFit(f: FooterFit): number {
  for (let n = f.hints.length; n > 0; n--) {
    const shown = f.hints.slice(0, n);
    const h = shown.reduce((a, b) => a + b, 0) + f.hintGap * (n - 1);
    const side = (f.width - h) / 2;
    if (side - f.left >= f.minGap && side - f.right >= f.minGap) return n;
  }
  return 0;
}
