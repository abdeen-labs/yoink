// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The settings page's search (ui-spec 8.1): the query is split on white space, and a row is
// found when every term appears, ignoring case, somewhere in its searchable text (its section
// title, its group's name, its label, its help and its keywords). Pure, so Node tests it
// (settings-search.test.ts).

/** The terms of a query, lower-cased: `'  Mic  GAIN '` is `['mic', 'gain']`. */
export function searchTerms(query: string): string[] {
  return query
    .toLowerCase()
    .split(/\s+/)
    .filter((t) => t !== '');
}

/** Whether every term appears in one of the texts. No terms match everything. */
export function matchesAll(terms: readonly string[], texts: readonly (string | null | undefined)[]): boolean {
  if (terms.length === 0) return true;
  const hay = texts
    .filter((t): t is string => typeof t === 'string' && t !== '')
    .join('\n')
    .toLowerCase();
  return terms.every((t) => hay.includes(t));
}

export interface TextPart {
  text: string;
  /** This part is a found term. */
  hit: boolean;
}

/**
 * The text cut into parts, with every place a term appears marked (overlapping and touching
 * places joined into one). The parts put together are the text unchanged.
 */
export function highlightParts(text: string, terms: readonly string[]): TextPart[] {
  if (text === '') return [];
  const lower = text.toLowerCase();
  const ranges: [number, number][] = [];
  for (const term of terms) {
    if (term === '') continue;
    let at = lower.indexOf(term);
    while (at !== -1) {
      ranges.push([at, at + term.length]);
      at = lower.indexOf(term, at + 1);
    }
  }
  if (ranges.length === 0) return [{ text, hit: false }];
  ranges.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const merged: [number, number][] = [];
  for (const r of ranges) {
    const last = merged[merged.length - 1];
    if (last && r[0] <= last[1]) last[1] = Math.max(last[1], r[1]);
    else merged.push([r[0], r[1]]);
  }
  const parts: TextPart[] = [];
  let pos = 0;
  for (const [from, to] of merged) {
    if (from > pos) parts.push({ text: text.slice(pos, from), hit: false });
    parts.push({ text: text.slice(from, to), hit: true });
    pos = to;
  }
  if (pos < text.length) parts.push({ text: text.slice(pos), hit: false });
  return parts;
}

/** What the page announces for a search: `1 setting`, `3 settings`, `No settings match`. */
export function resultsText(count: number): string {
  if (count === 0) return 'No settings match';
  return count === 1 ? '1 setting' : `${count} settings`;
}
