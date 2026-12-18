// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

/** Splits a hotkey string such as `Alt+F8` or `Ctrl+Shift++` into key labels. */
export function splitCombo(combo: string): string[] {
  const parts: string[] = [];
  let current = '';
  for (let i = 0; i < combo.length; i++) {
    const c = combo[i] ?? '';
    if (c === '+' && current !== '') {
      parts.push(current.trim());
      current = '';
    } else {
      current += c;
    }
  }
  if (current.trim() !== '') parts.push(current.trim());
  return parts;
}
