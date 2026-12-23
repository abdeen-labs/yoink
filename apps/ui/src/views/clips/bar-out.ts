// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// How a floating bar leaves (ui-spec 5.5): the way it came, backward. It lifts a little, then
// sinks and fades. Put it on the element the view places the bar with, as `out:barOut`: Svelte
// keeps what the bar says until it is gone and lets the pointer through meanwhile.

import { backIn } from 'svelte/easing';
import type { TransitionConfig } from 'svelte/transition';
import { reducedMotion, tokenMs, tokenPx } from '../../lib/ui/tokens';

export function barOut(_node: Element): TransitionConfig {
  if (reducedMotion()) return { duration: 0 };
  const sink = tokenPx('--clips-bar-rise');
  return {
    duration: tokenMs('--t-panel'),
    easing: backIn,
    css: (t, u) => `opacity: ${Math.min(1, Math.max(0, t))}; transform: translateY(${u * sink}px)`,
  };
}
