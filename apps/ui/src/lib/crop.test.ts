// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// Checks of crop.ts, run by `npm run check` with Node's type stripping.

import { aspectOf, cropWeight, HANDLES, largestCrop, MIN_CROP, moveCrop, normalizeCrop, previewLayout, ratioOf, resizeCrop, wholePicture } from './crop.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

const hd = { width: 1920, height: 1080 };
const crop = (x: number, y: number, width: number, height: number) => ({ x, y, width, height });

eq(normalizeCrop(crop(101, 51, 801, 601), hd), crop(102, 52, 802, 602), 'even edges');
eq(normalizeCrop(crop(0, 0, 1920, 1080), hd), null, 'the whole picture is no crop');
eq(normalizeCrop(crop(1800, 1000, 400, 400), hd), crop(1520, 680, 400, 400), 'moved inside');
eq(normalizeCrop(crop(0, 0, 10, 10), hd), crop(0, 0, MIN_CROP, MIN_CROP), 'not too small');
eq(normalizeCrop(crop(0, 0, 50, 50), { width: 120, height: 90 }), null, 'a picture smaller than the limit is not cropped');
eq(normalizeCrop(crop(NaN, 0, 500, 500), hd), null, 'not a number');
eq(normalizeCrop(crop(0, 0, 1365, 767), { width: 1365, height: 767 }), null, 'a picture with odd sides, whole');

const tall = normalizeCrop(largestCrop(9 / 16, hd, null), hd);
eq(tall, crop(656, 0, 608, 1080), 'the largest 9:16 in the middle');
eq(aspectOf(tall), '9:16', 'its shape is known again');
eq(normalizeCrop(largestCrop(16 / 9, hd, tall), hd), null, '16:9 of a 16:9 clip is the whole picture');
eq(normalizeCrop(largestCrop(1, hd, crop(1700, 0, 200, 1080)), hd), crop(840, 0, 1080, 1080), 'around the old middle, inside');
eq([aspectOf(null), aspectOf(crop(0, 0, 700, 300))], ['free', 'free'], 'no crop and another shape');

eq(moveCrop(crop(656, 0, 608, 1080), 5000, -40, hd), crop(1312, 0, 608, 1080), 'moving stops at the edges');

eq(resizeCrop(crop(400, 200, 800, 600), 'e', 100, 50, hd, null), crop(400, 200, 900, 600), 'an edge moves one way');
eq(resizeCrop(crop(400, 200, 800, 600), 'nw', -100, 50, hd, null), crop(300, 250, 900, 550), 'a corner moves both');
eq(resizeCrop(crop(400, 200, 800, 600), 'w', 5000, 0, hd, null), crop(1040, 200, MIN_CROP, 600), 'not through the other side');
eq(resizeCrop(crop(400, 200, 800, 600), 'se', 5000, 5000, hd, null), crop(400, 200, 1520, 880), 'not out of the picture');
eq(resizeCrop(crop(400, 200, 400, 400), 'se', 100, 20, hd, 1), crop(400, 200, 500, 500), 'a held shape follows the larger pull');
eq(resizeCrop(crop(400, 200, 400, 400), 'e', 100, 0, hd, 1), crop(400, 150, 500, 500), 'an edge grows a held shape from its middle');
eq(resizeCrop(crop(0, 0, 608, 1080), 'e', 300, 0, hd, 9 / 16), crop(0, 0, 608, 1080), 'no room for a held shape');

// Whatever is dragged wherever, the frame stays inside, large enough and in shape.
for (const handle of HANDLES) {
  for (const ratio of [null, 1, 9 / 16, 16 / 9, 4 / 5]) {
    for (const dx of [-3000, -333, -7, 7, 333, 3000]) {
      for (const dy of [-3000, -77, 0, 77, 3000]) {
        const start = normalizeCrop(ratio ? { ...largestCrop(ratio, { width: 900, height: 700 }, null), x: 300, y: 200 } : crop(300, 200, 640, 480), hd)!;
        const c = resizeCrop(start, handle, dx, dy, hd, ratio);
        const n = normalizeCrop(c, hd) ?? wholePicture(hd);
        const near = (['x', 'y', 'width', 'height'] as const).every((k) => Math.abs(n[k] - c[k]) <= 1);
        const shaped = ratio === null || Math.abs(c.width - c.height * ratio) <= 3;
        if (!near || !shaped) throw new Error(`${handle} ${ratio} by ${dx},${dy}: ${JSON.stringify(c)}`);
        checks++;
      }
    }
  }
}

eq(ratioOf('4:5'), 0.8, 'a ratio');
eq([cropWeight(null, hd), cropWeight(crop(0, 0, 960, 540), hd)], [1, 0.5], 'the weight of a crop');

const whole = previewLayout({ width: 1000, height: 540 }, hd, wholePicture(hd));
eq(whole.frame, { left: 20, top: 0, width: 960, height: 540 }, 'the whole picture is centered');
const part = previewLayout({ width: 1000, height: 540 }, hd, crop(656, 0, 608, 1080));
eq(part.frame, { left: 348, top: 0, width: 304, height: 540 }, 'a crop is as high as the box');
eq(part.video, { left: -328, top: -0, width: 960, height: 540 }, 'the video is moved so the crop shows');
const inset = previewLayout({ width: 1000, height: 700 }, hd, wholePicture(hd), { x: 20, top: 20, bottom: 140 });
eq(inset.frame, { left: 20, top: 20, width: 960, height: 540 }, 'room around the picture');

console.log(`crop: ${checks} checks passed`);
