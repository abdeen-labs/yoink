// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

/** Windows' default double-click time (ms). */
const DOUBLE_CLICK_MS = 500;
/** How far the pointer may move between the two clicks (px). */
const SLOP = 4;
const EVENTS = ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click', 'dblclick'] as const;

/**
 * A click that replaces the view may be the first half of a double click. The second half then
 * lands on whatever the new view has at that place (in the editor it would start playback or
 * move the playhead), so it is dropped. `first` is the click; one made by a script has no
 * second half.
 */
export function dropSecondClick(first: MouseEvent): void {
  if (!first.isTrusted) return;
  let pressed = false;
  const stop = () => {
    for (const name of EVENTS) window.removeEventListener(name, drop, true);
  };
  const drop = (e: MouseEvent) => {
    if (Math.abs(e.clientX - first.clientX) > SLOP || Math.abs(e.clientY - first.clientY) > SLOP) return;
    e.stopImmediatePropagation();
    e.preventDefault();
    if (e.type === 'pointerdown') pressed = true;
    // `dblclick` follows its click in the same task.
    if (e.type === 'click') setTimeout(stop, 0);
  };
  for (const name of EVENTS) window.addEventListener(name, drop, true);
  // A second press in time is followed to its click, however long the button is held.
  setTimeout(() => {
    if (!pressed) stop();
  }, DOUBLE_CLICK_MS);
}
