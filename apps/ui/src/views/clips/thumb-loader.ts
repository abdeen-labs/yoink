// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Lazy thumbnails (ui-spec 5.2): two IntersectionObservers for all cells — one for the visible
// viewport (high priority) and one about one viewport ahead (preload). Visible cells always start
// before off-screen preload cells, so fast scrolling populates on-screen thumbnails first. A cell
// that leaves before its request starts is dropped from the queue. At most two requests run at
// once (matching the backend's thumbnail FFmpeg cap), so scrolling fast through 1,000 clips does
// not pile up work.

const MAX_RUNNING = 2;

export class ThumbLoader {
  private readonly nearObserver: IntersectionObserver | null;
  private readonly visibleObserver: IntersectionObserver | null;
  /** Cell element -> the work to run when it is near. */
  private readonly cells = new Map<Element, () => Promise<void>>();
  /** Currently visible cells waiting to start (drained first). */
  private readonly visibleQueue = new Set<Element>();
  /** Off-screen near cells waiting to start (drained when visibleQueue is empty). */
  private readonly nearQueue = new Set<Element>();
  private running = 0;

  constructor(root: Element | null) {
    if (typeof IntersectionObserver === 'undefined') {
      this.nearObserver = null;
      this.visibleObserver = null;
      return;
    }
    this.visibleObserver = new IntersectionObserver((entries) => this.onVisible(entries), {
      root,
      rootMargin: '0px',
    });
    this.nearObserver = new IntersectionObserver((entries) => this.onNear(entries), {
      root,
      // One viewport above and below.
      rootMargin: '100% 0px',
    });
  }

  /** Watches `el`; `load` runs once when it comes near (unless unwatched first). */
  watch(el: Element, load: () => Promise<void>): void {
    this.cells.set(el, load);
    this.visibleObserver?.observe(el);
    this.nearObserver?.observe(el);
  }

  unwatch(el: Element): void {
    this.cells.delete(el);
    this.visibleQueue.delete(el);
    this.nearQueue.delete(el);
    this.visibleObserver?.unobserve(el);
    this.nearObserver?.unobserve(el);
  }

  disconnect(): void {
    this.visibleObserver?.disconnect();
    this.nearObserver?.disconnect();
    this.cells.clear();
    this.visibleQueue.clear();
    this.nearQueue.clear();
  }

  private onVisible(entries: IntersectionObserverEntry[]): void {
    for (const e of entries) {
      if (!this.cells.has(e.target)) continue;
      if (e.isIntersecting) {
        this.nearQueue.delete(e.target);
        this.visibleQueue.add(e.target);
      } else {
        this.visibleQueue.delete(e.target);
      }
    }
    this.pump();
  }

  private onNear(entries: IntersectionObserverEntry[]): void {
    for (const e of entries) {
      if (!this.cells.has(e.target)) continue;
      if (e.isIntersecting) {
        if (!this.visibleQueue.has(e.target)) this.nearQueue.add(e.target);
      } else {
        this.nearQueue.delete(e.target);
        this.visibleQueue.delete(e.target);
      }
    }
    this.pump();
  }

  private nextQueued(): Element | undefined {
    const v = this.visibleQueue.values().next();
    if (!v.done) {
      this.visibleQueue.delete(v.value);
      return v.value;
    }
    const n = this.nearQueue.values().next();
    if (!n.done) {
      this.nearQueue.delete(n.value);
      return n.value;
    }
    return undefined;
  }

  private pump(): void {
    while (this.running < MAX_RUNNING) {
      const el = this.nextQueued();
      if (!el) return;
      const load = this.cells.get(el);
      if (!load) continue;
      // Once started, a cell is not watched any more.
      this.cells.delete(el);
      this.visibleObserver?.unobserve(el);
      this.nearObserver?.unobserve(el);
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
