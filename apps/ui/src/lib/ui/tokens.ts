// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Reads timing tokens from styles/tokens.css, so scripts carry no duration literals.

const msCache = new Map<string, number>();
const pxCache = new Map<string, number>();
const strCache = new Map<string, string>();

/** A `ms` or `s` duration token (such as `--t-tooltip-delay`) in milliseconds. */
export function tokenMs(name: `--${string}`): number {
  const hit = msCache.get(name);
  if (hit !== undefined) return hit;
  const raw = tokenString(name);
  const n = parseFloat(raw);
  const ms = Number.isFinite(n) ? (raw.endsWith('ms') ? n : raw.endsWith('s') ? n * 1000 : n) : 0;
  msCache.set(name, ms);
  return ms;
}

/** A `px` size token in pixels (cached after first lookup). */
export function tokenPx(name: `--${string}`): number {
  const hit = pxCache.get(name);
  if (hit !== undefined) return hit;
  const n = parseFloat(tokenString(name));
  const px = Number.isFinite(n) ? n : 0;
  pxCache.set(name, px);
  return px;
}

/** A token's raw value, such as an easing, color or angle (cached after first lookup). */
export function tokenString(name: `--${string}`): string {
  const hit = strCache.get(name);
  if (hit !== undefined) return hit;
  const val = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  strCache.set(name, val);
  return val;
}

/** True when the user asked for reduced motion: nothing animates (ui-spec 2.3). */
export function reducedMotion(): boolean {
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}
