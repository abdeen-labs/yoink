// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Reads timing tokens from styles/tokens.css, so scripts carry no duration literals.

const cache = new Map<string, number>();

/** A `ms` or `s` duration token (such as `--t-tooltip-delay`) in milliseconds. */
export function tokenMs(name: `--${string}`): number {
  const hit = cache.get(name);
  if (hit !== undefined) return hit;
  const raw = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  const n = parseFloat(raw);
  const ms = Number.isFinite(n) ? (raw.endsWith('ms') ? n : raw.endsWith('s') ? n * 1000 : n) : 0;
  cache.set(name, ms);
  return ms;
}

/** A `px` size token in pixels. */
export function tokenPx(name: `--${string}`): number {
  const raw = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  const n = parseFloat(raw);
  return Number.isFinite(n) ? n : 0;
}

/** A token's raw value, such as an easing or an angle. */
export function tokenString(name: `--${string}`): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

/** True when the user asked for reduced motion: nothing animates (ui-spec 2.3). */
export function reducedMotion(): boolean {
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}
