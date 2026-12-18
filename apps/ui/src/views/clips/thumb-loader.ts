// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Lazy thumbnails (ui-spec 5.2): one IntersectionObserver for all cells, about one viewport
// ahead. A cell that comes near asks for its thumbnail; a cell that leaves before its request
// started is dropped from the queue. At most two requests run at once (the backend's FFmpeg
// limit), so scrolling fast through 1,000 clips does not pile up work.

const MAX_RUNNING = 2;

export class ThumbLoader {
  private readonly observer: IntersectionObserver | null;
  /** Cell element -> the work to run when it is near. */
  private readonly cells = new Map<Element, () => Promise<void>>();
  /** Near cells waiting to start, in the order they came near. */
  private readonly queue = new Set<Element>();
  private running = 0;

  constructor(root: Element | null) {
    this.observer =
      typeof IntersectionObserver === 'undefined'
        ? null
        : new IntersectionObserver((entries) => this.onEntries(entries), {
            root,
            // One viewport above and below.
            rootMargin: '100% 0px',
          });
  }

  /** Watches `el`; `load` runs once when it comes near (unless unwatched first). */
  watch(el: Element, load: () => Promise<void>): void {
    this.cells.set(el, load);
    this.observer?.observe(el);
  }

  unwatch(el: Element): void {
    this.cells.delete(el);
    this.queue.delete(el);
    this.observer?.unobserve(el);
  }

  disconnect(): void {
    this.observer?.disconnect();
    this.cells.clear();
    this.queue.clear();
  }

  private onEntries(entries: IntersectionObserverEntry[]): void {
    for (const e of entries) {
      if (!this.cells.has(e.target)) continue;
      if (e.isIntersecting) this.queue.add(e.target);
      else this.queue.delete(e.target);
    }
    this.pump();
  }

  private pump(): void {
    while (this.running < MAX_RUNNING) {
      const next = this.queue.values().next();
      if (next.done) return;
      const el = next.value;
      this.queue.delete(el);
      const load = this.cells.get(el);
      if (!load) continue;
      // Once started, a cell is not watched any more.
      this.cells.delete(el);
      this.observer?.unobserve(el);
      this.running += 1;
      load()
        .catch(() => undefined)
        .finally(() => {
          this.running -= 1;
          this.pump();
        });
    }
  }
}
