// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// The tooltip attachment. One shared tooltip (Tooltip.svelte, mounted once by the app) shows the
// text of whichever element asked last: after --t-tooltip-delay of hover, or at once on
// keyboard focus.

import { fromAction, type Attachment } from 'svelte/attachments';
import { focusRingShown } from '../desktop-input';
import { tokenMs } from './tokens';

export interface TooltipOptions {
  text: string;
  /** Shortcut shown as keycaps, such as `Ctrl+E`. */
  shortcut?: string | undefined;
}

export const tooltipState = $state<{ text: string; shortcut: string | undefined; anchor: HTMLElement | null }>({
  text: '',
  shortcut: undefined,
  anchor: null,
});

function normalize(o: TooltipOptions | string): TooltipOptions {
  return typeof o === 'string' ? { text: o } : o;
}

/** `{@attach tooltip(() => text)}`: a function, so a changed text updates the tooltip in place. */
export function tooltip(content: () => TooltipOptions | string): Attachment<HTMLElement> {
  return fromAction(attachTooltip, content);
}

function attachTooltip(node: HTMLElement, initial: TooltipOptions | string) {
  let opts = normalize(initial);
  let timer: ReturnType<typeof setTimeout> | null = null;

  const show = () => {
    if (!opts.text) return;
    tooltipState.text = opts.text;
    tooltipState.shortcut = opts.shortcut;
    tooltipState.anchor = node;
  };
  const cancel = () => {
    if (timer !== null) clearTimeout(timer);
    timer = null;
  };
  const hide = () => {
    cancel();
    if (tooltipState.anchor === node) tooltipState.anchor = null;
  };
  const onEnter = () => {
    cancel();
    timer = setTimeout(show, tokenMs('--t-tooltip-delay'));
  };
  const onFocus = () => {
    if (focusRingShown() && node.matches(':focus-visible')) show();
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'Escape') hide();
  };

  node.addEventListener('pointerenter', onEnter);
  node.addEventListener('pointerleave', hide);
  node.addEventListener('pointerdown', hide);
  node.addEventListener('focus', onFocus);
  node.addEventListener('blur', hide);
  node.addEventListener('keydown', onKey);
  if (opts.shortcut) node.setAttribute('aria-keyshortcuts', opts.shortcut);

  return {
    update(next: TooltipOptions | string) {
      opts = normalize(next);
      if (opts.shortcut) node.setAttribute('aria-keyshortcuts', opts.shortcut);
      else node.removeAttribute('aria-keyshortcuts');
      if (tooltipState.anchor === node) {
        tooltipState.text = opts.text;
        tooltipState.shortcut = opts.shortcut;
      }
    },
    destroy() {
      hide();
      node.removeEventListener('pointerenter', onEnter);
      node.removeEventListener('pointerleave', hide);
      node.removeEventListener('pointerdown', hide);
      node.removeEventListener('focus', onFocus);
      node.removeEventListener('blur', hide);
      node.removeEventListener('keydown', onKey);
    },
  };
}
