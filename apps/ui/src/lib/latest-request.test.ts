// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Checks of latest-request.ts, run by `npm run check` with Node's type stripping.

import { LatestRequest } from './latest-request.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

const tick = () => new Promise<void>((r) => setTimeout(r, 0));

/** A backend whose answers the test releases one by one. */
function harness(failOn: number[] = []) {
  const sent: number[] = [];
  const delivered: number[] = [];
  const waiting: (() => void)[] = [];
  let open = 0;
  let maxOpen = 0;
  const req = new LatestRequest<number, number>(
    (n) => {
      sent.push(n);
      open++;
      maxOpen = Math.max(maxOpen, open);
      return new Promise((resolve, reject) => {
        waiting.push(() => {
          open--;
          if (failOn.includes(n)) reject(new Error('refused'));
          else resolve(n * 10);
        });
      });
    },
    (r) => delivered.push(r),
  );
  const release = async () => {
    waiting.shift()?.();
    await tick();
  };
  return { req, sent, delivered, release, maxOpen: () => maxOpen };
}

{
  const h = harness();
  h.req.request(1);
  eq(h.sent, [1], 'the first input is sent at once');
  eq(h.req.inFlight, true, 'in flight');
  // A slider moves: three more edits while the first request is out.
  h.req.request(2);
  h.req.request(3);
  h.req.request(4);
  eq(h.sent, [1], 'nothing more is sent while one is in flight');
  await h.release();
  eq(h.delivered, [10], 'the first answer is shown (the value stays live)');
  eq(h.sent, [1, 4], 'then only the latest input is sent');
  await h.release();
  eq(h.delivered, [10, 40], 'and its answer follows');
  eq(h.req.inFlight, false, 'idle again');
  eq(h.maxOpen(), 1, 'never more than one request in flight');
  h.req.request(5);
  eq(h.sent, [1, 4, 5], 'an edit when idle goes at once');
  await h.release();
  eq(h.delivered, [10, 40, 50], 'answered');
}

{
  const h = harness([1]);
  h.req.request(1);
  h.req.request(2);
  await h.release();
  eq(h.delivered, [], 'a failed request delivers nothing');
  eq(h.sent, [1, 2], 'but the waiting input is still sent');
  await h.release();
  eq(h.delivered, [20], 'and answered');
}

{
  const h = harness();
  h.req.request(1);
  h.req.request(2);
  h.req.close();
  await h.release();
  eq(h.delivered, [], 'nothing is delivered after close');
  eq(h.sent, [1], 'and the waiting input is dropped');
  h.req.request(3);
  eq(h.sent, [1], 'requests after close are ignored');
}

console.log(`latest-request: ${checks} checks passed`);
