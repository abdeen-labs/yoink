// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// Geometry of the selection box in the library (ui-spec 5.5), as pure functions, checked by
// `node src/views/clips/marquee.test.ts`.

export interface Point {
  x: number;
  y: number;
}

export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/** The pointer moved far enough from where it was pressed to draw a box. */
export function isDrag(from: Point, to: Point, threshold: number): boolean {
  return Math.hypot(to.x - from.x, to.y - from.y) >= threshold;
}

/** The box between two corners, kept inside a content area of this size. */
export function boxBetween(a: Point, b: Point, width: number, height: number): Box {
  const x = (v: number) => Math.min(width, Math.max(0, v));
  const y = (v: number) => Math.min(height, Math.max(0, v));
  return {
    left: Math.min(x(a.x), x(b.x)),
    top: Math.min(y(a.y), y(b.y)),
    right: Math.max(x(a.x), x(b.x)),
    bottom: Math.max(y(a.y), y(b.y)),
  };
}

export function overlaps(a: Box, b: Box): boolean {
  return a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
}

/**
 * How fast the grid scrolls (px per second, negative is up) with the pointer at `y` in a view
 * from `top` to `bottom`: nothing until it is within `edge` of an end, then faster the closer it
 * gets, and `max` at the end and beyond.
 */
export function scrollSpeed(y: number, top: number, bottom: number, edge: number, max: number): number {
  const up = Math.min(1, Math.max(0, (top + edge - y) / edge));
  const down = Math.min(1, Math.max(0, (y - (bottom - edge)) / edge));
  // `+ 0` turns -0 into 0.
  return (down - up) * max + 0;
}
