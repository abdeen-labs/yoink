// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// Drawing a selection box over the library grid (ui-spec 5.5): a press anywhere in the grid that
// moves a few pixels becomes a box, the grid scrolls while the pointer is near its top or
// bottom, and Escape puts everything back. This class owns the pointer and the box; what the box
// selects is the grid's business (Clips.svelte). Nothing runs unless a button is held.

import { tokenPx } from '../../lib/ui/tokens';
import { boxBetween, isDrag, scrollSpeed, type Box, type Point } from './marquee-box';

/** Parts of the grid with a press of their own. */
const OWN_PRESS = 'button, input, .check, .share';

export interface MarqueeEvents {
  /** The scrolling element, which holds the box and whose content it is measured in. */
  area: () => HTMLElement | undefined;
  /** A box is being drawn; with `add` (Ctrl or Shift) it adds to the selection. */
  begin: (add: boolean) => void;
  /** The box moved: `box` in client coordinates. */
  change: (box: Box) => void;
  /** The box is finished. */
  end: () => void;
  /** Escape: the selection is what it was before. */
  cancel: () => void;
  /** The press ended without a box. */
  tap: (e: PointerEvent) => void;
}

export class Marquee {
  /** The box in the content coordinates of the area; null while none is drawn. */
  box: Box | null = $state.raw(null);

  private from: Point | null = null;
  private pointer: Point = { x: 0, y: 0 };
  private pointerId = -1;
  private frame = 0;
  private lastTime = 0;
  private lastKey = '';

  constructor(private readonly on: MarqueeEvents) {}

  /** `pointerdown` on the area. */
  down(e: PointerEvent): void {
    const area = this.on.area();
    if (!area || this.from || e.button !== 0 || !e.isPrimary || e.pointerType === 'touch') return;
    if (!(e.target instanceof Element) || e.target.closest(OWN_PRESS)) return;
    const r = area.getBoundingClientRect();
    // The scroll bar belongs to the browser.
    if (e.clientX >= r.left + area.clientWidth) return;
    this.pointerId = e.pointerId;
    this.pointer = { x: e.clientX, y: e.clientY };
    this.from = { x: e.clientX - r.left + area.scrollLeft, y: e.clientY - r.top + area.scrollTop };
    window.addEventListener('pointermove', this.onMove);
    window.addEventListener('pointerup', this.onUp);
    window.addEventListener('pointercancel', this.onLost);
    window.addEventListener('blur', this.onLost);
    window.addEventListener('keydown', this.onKey, true);
  }

  /** The view goes away. */
  destroy(): void {
    this.release();
  }

  private onMove = (e: PointerEvent): void => {
    if (e.pointerId !== this.pointerId || !this.from) return;
    const area = this.on.area();
    if (!area) return;
    this.pointer = { x: e.clientX, y: e.clientY };
    if (this.box) return;
    if (!isDrag(this.from, this.inContent(area), tokenPx('--clips-box-threshold'))) return;
    // Moves outside the window keep coming, and the clips under the pointer do not react.
    area.setPointerCapture(e.pointerId);
    this.on.begin(e.ctrlKey || e.shiftKey);
    this.lastTime = performance.now();
    this.lastKey = '';
    this.draw(area);
    this.frame = requestAnimationFrame(this.tick);
  };

  private onUp = (e: PointerEvent): void => {
    if (e.pointerId !== this.pointerId) return;
    const area = this.on.area();
    if (this.box && area) {
      this.pointer = { x: e.clientX, y: e.clientY };
      this.draw(area);
    }
    this.finish(e);
  };

  private onLost = (): void => this.finish(null);

  private onKey = (e: KeyboardEvent): void => {
    if (e.key !== 'Escape' || !this.box) return;
    e.preventDefault();
    e.stopPropagation();
    this.release();
    // The button is still held: its release is no click on whatever is there.
    window.addEventListener('pointerup', dropNextClick, { once: true });
    this.on.cancel();
  };

  private finish(e: PointerEvent | null): void {
    const drawn = this.box !== null;
    this.release();
    if (drawn) {
      dropNextClick();
      this.on.end();
    } else if (e) this.on.tap(e);
  }

  /** Once a frame while a box is drawn: scroll near the ends, and follow pointer and scroll. */
  private tick = (now: number): void => {
    const area = this.on.area();
    if (!this.box || !area) return;
    const r = area.getBoundingClientRect();
    const speed = scrollSpeed(this.pointer.y, r.top, r.bottom, tokenPx('--clips-box-edge'), tokenPx('--clips-box-speed'));
    const dt = Math.min(0.1, Math.max(0, (now - this.lastTime) / 1000));
    this.lastTime = now;
    if (speed !== 0) area.scrollTop += speed * dt;
    this.draw(area);
    this.frame = requestAnimationFrame(this.tick);
  };

  private draw(area: HTMLElement): void {
    if (!this.from) return;
    const key = `${this.pointer.x} ${this.pointer.y} ${area.scrollTop}`;
    if (key === this.lastKey) return;
    this.lastKey = key;
    const box = boxBetween(this.from, this.inContent(area), area.clientWidth, area.scrollHeight);
    this.box = box;
    const r = area.getBoundingClientRect();
    const dx = r.left - area.scrollLeft;
    const dy = r.top - area.scrollTop;
    this.on.change({ left: box.left + dx, top: box.top + dy, right: box.right + dx, bottom: box.bottom + dy });
  }

  /** The pointer in the content coordinates of the area. */
  private inContent(area: HTMLElement): Point {
    const r = area.getBoundingClientRect();
    return { x: this.pointer.x - r.left + area.scrollLeft, y: this.pointer.y - r.top + area.scrollTop };
  }

  private release(): void {
    cancelAnimationFrame(this.frame);
    const area = this.on.area();
    if (area?.hasPointerCapture(this.pointerId)) area.releasePointerCapture(this.pointerId);
    this.box = null;
    this.from = null;
    this.pointerId = -1;
    window.removeEventListener('pointermove', this.onMove);
    window.removeEventListener('pointerup', this.onUp);
    window.removeEventListener('pointercancel', this.onLost);
    window.removeEventListener('blur', this.onLost);
    window.removeEventListener('keydown', this.onKey, true);
  }
}

/** The click that follows this very `pointerup`, if any, reaches nothing. */
function dropNextClick(): void {
  const drop = (e: MouseEvent) => {
    e.stopPropagation();
    e.preventDefault();
  };
  window.addEventListener('click', drop, true);
  // The click comes in the same task as the pointerup.
  setTimeout(() => window.removeEventListener('click', drop, true), 0);
}
