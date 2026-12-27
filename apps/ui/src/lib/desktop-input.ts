// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// The page is a desktop window, not a web page. This turns off what the browser engine adds on its
// own: a focus ring on whatever was clicked last as soon as any key is pressed, Space scrolling the
// page, its right-click menu, and dragging pictures out of the page. (The browser's shortcuts, such as reload and
// print, are turned off where the window is made, in main.rs.)

/** Keys that move the focus. */
const MOVES = new Set(['Tab', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End', 'PageUp', 'PageDown']);
/** A focus change this soon after such a key was made by it (ms). */
const MOVE_MS = 250;
/** On the root element while the focus ring shows (base.css). */
const RING = 'data-focus-ring';

const NOT_TYPED = new Set(['checkbox', 'radio', 'range', 'button', 'submit', 'reset']);

/** A field that text is typed into. */
export function isTextField(el: EventTarget | null): el is HTMLElement {
  if (!(el instanceof HTMLElement)) return false;
  if (el.isContentEditable || el instanceof HTMLTextAreaElement) return true;
  return el instanceof HTMLInputElement && !NOT_TYPED.has(el.type);
}

/** A field that holds a number (NumberField), where a space means nothing. */
export function isNumberField(el: EventTarget | null): el is HTMLInputElement {
  return el instanceof HTMLInputElement && el.inputMode === 'decimal';
}

/** The focus ring shows only where the keyboard moved the focus, until the next press. */
export function focusRingShown(): boolean {
  return document.documentElement.hasAttribute(RING);
}

/** Installs the window's listeners; returns their removal. */
export function desktopInput(): () => void {
  const root = document.documentElement;
  let movedAt = -Infinity;

  const onKey = (e: KeyboardEvent) => {
    movedAt = MOVES.has(e.key) && !e.altKey && !e.metaKey ? e.timeStamp : -Infinity;
  };
  const onFocus = (e: FocusEvent) => {
    if (e.timeStamp - movedAt < MOVE_MS) root.setAttribute(RING, '');
  };
  const onPress = () => {
    movedAt = -Infinity;
    root.removeAttribute(RING);
  };
  // Space presses a focused control and is typed in a field; otherwise it would scroll the page.
  const onSpace = (e: KeyboardEvent) => {
    if (e.key !== ' ' || isTextField(e.target)) return;
    if (!(e.target instanceof Element && e.target.closest('button, input, select, summary, a'))) e.preventDefault();
  };
  // Cut, copy and paste stay in reach in text fields and on selected text.
  const onContextMenu = (e: MouseEvent) => {
    if (!isTextField(e.target) && (window.getSelection()?.isCollapsed ?? true)) e.preventDefault();
  };
  const onDragStart = (e: DragEvent) => {
    if (!isTextField(e.target)) e.preventDefault();
  };

  // On the way down, so that a handler that stops an event does not hide it from here.
  window.addEventListener('keydown', onKey, true);
  window.addEventListener('focusin', onFocus, true);
  window.addEventListener('pointerdown', onPress, true);
  window.addEventListener('keydown', onSpace);
  window.addEventListener('contextmenu', onContextMenu);
  window.addEventListener('dragstart', onDragStart);
  return () => {
    window.removeEventListener('keydown', onKey, true);
    window.removeEventListener('keydown', onSpace);
    window.removeEventListener('focusin', onFocus, true);
    window.removeEventListener('pointerdown', onPress, true);
    window.removeEventListener('contextmenu', onContextMenu);
    window.removeEventListener('dragstart', onDragStart);
    root.removeAttribute(RING);
  };
}
