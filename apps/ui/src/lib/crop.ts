// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// Cropping a clip's picture (ui-spec 6), as pure functions: shapes, moving and resizing the
// frame, and where the preview draws the picture. A crop is in pixels of the clip's video with
// even edges, as the encoder needs them. No runtime imports, so `node src/lib/crop.test.ts` can
// check it as it is.

import type { Crop } from './api/types';

/** Smallest width and height of a crop (the exporter's limit too). */
export const MIN_CROP = 160;

export interface Size {
  width: number;
  height: number;
}

export interface Rect extends Size {
  left: number;
  top: number;
}

/** Shapes the frame can be held to. */
export const ASPECTS = ['free', '16:9', '9:16', '1:1', '4:5'] as const;
export type Aspect = (typeof ASPECTS)[number];

/** Edges and corners by compass direction. */
export const HANDLES = ['n', 'e', 's', 'w', 'nw', 'ne', 'se', 'sw'] as const;
export type Handle = (typeof HANDLES)[number];

const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));
const even = (v: number) => 2 * Math.round(v / 2);

/** The picture with even sides. */
function bounds(size: Size): Size {
  return { width: size.width - (size.width % 2), height: size.height - (size.height % 2) };
}

/** Width divided by height; null for a free shape. */
export function ratioOf(aspect: Aspect): number | null {
  if (aspect === 'free') return null;
  const [w, h] = aspect.split(':').map(Number);
  return w && h ? w / h : null;
}

export function wholePicture(size: Size): Crop {
  return { x: 0, y: 0, ...bounds(size) };
}

/** A crop with even edges, not too small and inside the picture; null when it is the whole picture. */
export function normalizeCrop(crop: Crop | null | undefined, size: Size): Crop | null {
  if (!crop || ![crop.x, crop.y, crop.width, crop.height].every(Number.isFinite)) return null;
  const b = bounds(size);
  if (b.width <= 0 || b.height <= 0) return null;
  const width = clamp(even(crop.width), Math.min(MIN_CROP, b.width), b.width);
  const height = clamp(even(crop.height), Math.min(MIN_CROP, b.height), b.height);
  if (width === b.width && height === b.height) return null;
  return { x: clamp(even(crop.x), 0, b.width - width), y: clamp(even(crop.y), 0, b.height - height), width, height };
}

/** The largest crop of a shape, around the middle of `from` as far as the picture allows. */
export function largestCrop(ratio: number, size: Size, from: Crop | null): Crop {
  const b = bounds(size);
  const c = from ?? wholePicture(size);
  const width = Math.min(b.width, b.height * ratio);
  const height = width / ratio;
  return {
    x: clamp(c.x + c.width / 2 - width / 2, 0, b.width - width),
    y: clamp(c.y + c.height / 2 - height / 2, 0, b.height - height),
    width,
    height,
  };
}

/** The shape a crop has; free when it is none of them, or there is no crop. */
export function aspectOf(crop: Crop | null): Aspect {
  if (!crop) return 'free';
  // Even edges move a side by up to one pixel.
  return ASPECTS.find((a) => Math.abs(crop.width - crop.height * (ratioOf(a) ?? Infinity)) <= 2) ?? 'free';
}

/** The frame moved by `dx`, `dy`, stopped at the edges of the picture. */
export function moveCrop(c: Crop, dx: number, dy: number, size: Size): Crop {
  const b = bounds(size);
  return { ...c, x: clamp(c.x + dx, 0, b.width - c.width), y: clamp(c.y + dy, 0, b.height - c.height) };
}

/** The frame with one edge or corner dragged by `dx`, `dy`; the opposite one stays. */
export function resizeCrop(c: Crop, handle: Handle, dx: number, dy: number, size: Size, ratio: number | null): Crop {
  const b = bounds(size);
  const sx = handle.includes('e') ? 1 : handle.includes('w') ? -1 : 0;
  const sy = handle.includes('s') ? 1 : handle.includes('n') ? -1 : 0;
  const minW = Math.min(MIN_CROP, b.width);
  const minH = Math.min(MIN_CROP, b.height);
  const right = c.x + c.width;
  const bottom = c.y + c.height;
  // Room from the side that stays; from the middle both ways when neither side is dragged.
  const roomX = sx > 0 ? b.width - c.x : sx < 0 ? right : 2 * Math.min(c.x + c.width / 2, b.width - c.x - c.width / 2);
  const roomY = sy > 0 ? b.height - c.y : sy < 0 ? bottom : 2 * Math.min(c.y + c.height / 2, b.height - c.y - c.height / 2);
  let width = c.width + sx * dx;
  let height = c.height + sy * dy;
  if (ratio === null) {
    width = clamp(width, minW, sx === 0 ? c.width : roomX);
    height = clamp(height, minH, sy === 0 ? c.height : roomY);
    if (sx === 0) width = c.width;
    if (sy === 0) height = c.height;
  } else {
    const wanted = sx === 0 ? height * ratio : sy === 0 ? width : Math.max(width, height * ratio);
    const most = Math.min(roomX, roomY * ratio);
    width = Math.min(most, Math.max(wanted, minW, minH * ratio));
    height = width / ratio;
  }
  width = even(width);
  height = even(height);
  return {
    x: sx > 0 ? c.x : sx < 0 ? right - width : c.x + (c.width - width) / 2,
    y: sy > 0 ? c.y : sy < 0 ? bottom - height : c.y + (c.height - height) / 2,
    width,
    height,
  };
}

/** What a cropped video weighs next to the whole one at the same quality (as the exporter plans it). */
export function cropWeight(crop: Crop | null, size: Size): number {
  const whole = size.width * size.height;
  return crop && whole > 0 ? Math.sqrt((crop.width * crop.height) / whole) : 1;
}

/** `608 × 1080`. */
export function sizeText(size: Size): string {
  return `${size.width} × ${size.height}`;
}

export interface Padding {
  x: number;
  top: number;
  bottom: number;
}

/**
 * Where the preview draws a clip: `shown` (the crop, or the whole picture) as large as the box
 * allows inside `pad`, and the whole video placed so that `shown` lands there.
 */
export function previewLayout(box: Size, size: Size, shown: Crop, pad: Padding = { x: 0, top: 0, bottom: 0 }): { frame: Rect; video: Rect } {
  const w = Math.max(1, box.width - 2 * pad.x);
  const h = Math.max(1, box.height - pad.top - pad.bottom);
  const scale = Math.min(w / shown.width, h / shown.height);
  const width = shown.width * scale;
  const height = shown.height * scale;
  return {
    frame: { left: pad.x + (w - width) / 2, top: pad.top + (h - height) / 2, width, height },
    video: { left: -shown.x * scale, top: -shown.y * scale, width: size.width * scale, height: size.height * scale },
  };
}
