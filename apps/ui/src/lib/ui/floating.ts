// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Positioning for popovers, menus and tooltips (fixed positioning in the top layer).

import { tokenPx } from './tokens';

/** An element to anchor to, or a point (context menus). */
export type Anchor = HTMLElement | { x: number; y: number };

export type Placement = 'bottom-start' | 'bottom-end' | 'top-start' | 'top-end' | 'top' | 'bottom';

function anchorRect(anchor: Anchor): DOMRect {
  if (anchor instanceof HTMLElement) return anchor.getBoundingClientRect();
  return new DOMRect(anchor.x, anchor.y, 0, 0);
}

/**
 * Places `el` next to `anchor`, `gap` pixels away, flipping vertically when it does not fit
 * and keeping it inside the viewport with an 8 px margin.
 */
export function place(el: HTMLElement, anchor: Anchor, placement: Placement, gap = tokenPx('--s-4')): void {
  const a = anchorRect(anchor);
  const w = el.offsetWidth;
  const h = el.offsetHeight;
  const vw = document.documentElement.clientWidth;
  const vh = document.documentElement.clientHeight;
  const margin = tokenPx('--s-8');

  let vertical = placement.startsWith('top') ? 'top' : 'bottom';
  if (vertical === 'bottom' && a.bottom + gap + h > vh - margin && a.top - gap - h >= margin) vertical = 'top';
  else if (vertical === 'top' && a.top - gap - h < margin && a.bottom + gap + h <= vh - margin) vertical = 'bottom';
  let top = vertical === 'bottom' ? a.bottom + gap : a.top - gap - h;

  let left: number;
  if (placement.endsWith('-end')) left = a.right - w;
  else if (placement.endsWith('-start')) left = a.left;
  else left = a.left + a.width / 2 - w / 2;

  left = Math.max(margin, Math.min(left, vw - margin - w));
  top = Math.max(margin, Math.min(top, vh - margin - h));
  // The side it opened on: popovers and menus grow from the edge nearest the anchor.
  el.dataset.side = vertical;
  el.style.left = `${Math.round(left)}px`;
  el.style.top = `${Math.round(top)}px`;
}

/** Elements that can take focus inside `root`, in tab order. */
export function focusables(root: HTMLElement): HTMLElement[] {
  const sel =
    'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';
  return [...root.querySelectorAll<HTMLElement>(sel)].filter((e) => !e.hasAttribute('inert'));
}

/**
 * Wires the dismissal rules of popovers and menus: Escape and a pointer press outside `el` (and
 * outside the opener) call `close(true)`; focus leaving both calls `close(false)`. Window
 * resizes re-run `reposition`. Returns the cleanup.
 */
export function dismissable(
  el: HTMLElement,
  anchor: Anchor | undefined,
  close: (returnFocus: boolean) => void,
  reposition: () => void,
): () => void {
  const opener = anchor instanceof HTMLElement ? anchor : null;
  const inside = (t: EventTarget | null) =>
    t instanceof Node && (el.contains(t) || (opener !== null && opener.contains(t)));

  const onPointer = (e: PointerEvent) => {
    if (!inside(e.target)) close(true);
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      close(true);
    }
  };
  const onFocusOut = (e: FocusEvent) => {
    if (e.relatedTarget !== null && !inside(e.relatedTarget)) close(false);
  };

  document.addEventListener('pointerdown', onPointer, true);
  el.addEventListener('keydown', onKey);
  el.addEventListener('focusout', onFocusOut);
  window.addEventListener('resize', reposition);
  return () => {
    document.removeEventListener('pointerdown', onPointer, true);
    el.removeEventListener('keydown', onKey);
    el.removeEventListener('focusout', onFocusOut);
    window.removeEventListener('resize', reposition);
  };
}

/** Returns focus to the opener if focus was inside the closed popup or nowhere. */
export function restoreFocus(el: HTMLElement | undefined, anchor: Anchor | undefined): void {
  if (!(anchor instanceof HTMLElement)) return;
  const active = document.activeElement;
  if (active === null || active === document.body || (el !== undefined && el.contains(active))) {
    anchor.focus({ preventScroll: true });
  }
}
