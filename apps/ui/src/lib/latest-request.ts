// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// At most one request in flight, the latest input sent next: used for the Settings page's buffer
// estimate, which follows every step of a slider without piling requests up behind each other.

export class LatestRequest<I, R> {
  private busy = false;
  private pending: { input: I } | null = null;
  private closed = false;
  private readonly send: (input: I) => Promise<R>;
  private readonly deliver: (result: R) => void;

  /**
   * @param send makes one request.
   * @param deliver receives each answer (also of an input that has been superseded, so the value
   *   stays live while a slider moves); failures are dropped.
   */
  constructor(send: (input: I) => Promise<R>, deliver: (result: R) => void) {
    this.send = send;
    this.deliver = deliver;
  }

  /** Asks for `input`: now if nothing is in flight, else once the current request returns. */
  request(input: I): void {
    if (this.closed) return;
    if (this.busy) {
      this.pending = { input };
      return;
    }
    this.busy = true;
    this.send(input).then(
      (r) => this.finish(r, true),
      () => this.finish(undefined, false),
    );
  }

  /** Stops delivering; a request in flight is ignored when it returns. */
  close(): void {
    this.closed = true;
    this.pending = null;
  }

  /** A request is in flight. */
  get inFlight(): boolean {
    return this.busy;
  }

  private finish(result: R | undefined, ok: boolean): void {
    this.busy = false;
    if (this.closed) return;
    // Only the answer for the latest input matters once a newer one waits; still showing this one
    // keeps the value moving with the slider.
    if (ok) this.deliver(result as R);
    const next = this.pending;
    this.pending = null;
    if (next) this.request(next.input);
  }
}
