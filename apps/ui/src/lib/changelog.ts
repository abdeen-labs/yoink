// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// CHANGELOG.md for the window (ui-spec 4.3): its version sections, and a section's body as simple
// blocks of inline runs for Notes.svelte. A small subset of Markdown, the one "Keep a Changelog"
// uses: `## [x] - date` sections, `###` subheadings, `- ` items whose text may go on over lines
// indented by two spaces, plain paragraphs, `**bold**`, `` `code` `` and `[text](url)` links,
// which become their text. Anything else is kept as plain text. The notes of an update come from
// the network, so nothing here makes HTML: the result is only ever rendered as text.

export interface ChangelogEntry {
  /** `0.1.0`, or `Unreleased`. */
  version: string;
  /** `2026-12-18`, as written after the heading; null when none. */
  date: string | null;
  /** The section without its `## [x]` line, trimmed of blank lines. */
  body: string;
}

/** One run of text inside a line. */
export interface Inline {
  kind: 'text' | 'bold' | 'code';
  text: string;
}

export type NotesBlock =
  | { kind: 'heading'; text: Inline[] }
  | { kind: 'list'; items: Inline[][] }
  | { kind: 'paragraph'; text: Inline[] };

const UNRELEASED = 'unreleased';

/** `## [0.1.0] - 2026-12-18`, `## [Unreleased]`, also without the brackets. */
const SECTION = /^##(?!#)\s+(?:\[([^\]]+)\]|(\S+))(?:\s+[-–—]\s+(.*?))?\s*$/;
/** A link reference definition: `[0.1.0]: https://…`. */
const LINK_DEF = /^\s{0,3}\[[^\]]+\]:\s*\S/;
const HEADING = /^#{1,6}\s+(.*?)\s*#*\s*$/;
const ITEM = /^\s{0,3}[-*+]\s+(.*)$/;
const CONTINUATION = /^\s{2,}\S/;

function lines(text: string): string[] {
  return text.replace(/\r\n?/g, '\n').split('\n');
}

function trimBlank(list: string[]): string[] {
  let start = 0;
  let end = list.length;
  while (start < end && list[start]!.trim() === '') start++;
  while (end > start && list[end - 1]!.trim() === '') end--;
  return list.slice(start, end);
}

/** A version as written or asked for: without a leading `v`, case ignored for `Unreleased`. */
function versionKey(v: string): string {
  const t = v.trim().replace(/^v(?=\d)/i, '');
  return t.toLowerCase() === UNRELEASED ? UNRELEASED : t;
}

/**
 * The version sections of a changelog, newest first as written. `Unreleased` is left out unless
 * `unreleased` is set. Text before the first section and link reference lines are dropped.
 */
export function parseChangelog(text: string, opts: { unreleased?: boolean } = {}): ChangelogEntry[] {
  const out: ChangelogEntry[] = [];
  let current: { version: string; date: string | null; lines: string[] } | null = null;
  const finish = () => {
    if (!current) return;
    if (opts.unreleased || versionKey(current.version) !== UNRELEASED) {
      out.push({ version: current.version, date: current.date, body: trimBlank(current.lines).join('\n') });
    }
    current = null;
  };
  for (const line of lines(text)) {
    const m = SECTION.exec(line);
    if (m) {
      finish();
      const version = (m[1] ?? m[2] ?? '').trim();
      const date = m[3]?.trim() || null;
      current = { version, date, lines: [] };
      continue;
    }
    if (LINK_DEF.test(line)) continue;
    current?.lines.push(line);
  }
  finish();
  return out;
}

/** The body of one version's section (`0.2.0`, `v0.2.0` or `Unreleased`); "" when there is none. */
export function notesFor(text: string, version: string): string {
  const key = versionKey(version);
  const entry = parseChangelog(text, { unreleased: true }).find((e) => versionKey(e.version) === key);
  return entry?.body ?? '';
}

/** Adds a run, joining it to the previous one when both are of the same kind. */
function push(runs: Inline[], kind: Inline['kind'], text: string): void {
  if (text === '') return;
  const last = runs[runs.length - 1];
  if (last && last.kind === kind) last.text += text;
  else runs.push({ kind, text });
}

/** Text outside code spans: links become their text, `**bold**` becomes bold runs. */
function plainAndBold(runs: Inline[], text: string): void {
  const unlinked = text
    // [text](url) and [text][ref] are their text; an image ![alt](src) is its alt text.
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/\[([^\]]+)\]\[[^\]]*\]/g, '$1');
  const re = /\*\*(?=\S)(.+?)\*\*/g;
  let at = 0;
  for (const m of unlinked.matchAll(re)) {
    push(runs, 'text', unlinked.slice(at, m.index));
    push(runs, 'bold', m[1] ?? '');
    at = m.index + m[0].length;
  }
  push(runs, 'text', unlinked.slice(at));
}

/** One line (or joined lines) of text as runs of plain, bold and code. */
export function parseInline(text: string): Inline[] {
  const runs: Inline[] = [];
  const re = /(`+)(.+?)\1/g;
  let at = 0;
  for (const m of text.matchAll(re)) {
    plainAndBold(runs, text.slice(at, m.index));
    push(runs, 'code', m[2] ?? '');
    at = m.index + m[0].length;
  }
  plainAndBold(runs, text.slice(at));
  return runs;
}

/** A section's body as headings, lists and paragraphs. */
export function parseNotes(body: string): NotesBlock[] {
  const blocks: NotesBlock[] = [];
  let paragraph: string[] = [];
  let items: string[][] | null = null;

  const endParagraph = () => {
    if (paragraph.length > 0) blocks.push({ kind: 'paragraph', text: parseInline(paragraph.join(' ')) });
    paragraph = [];
  };
  const endList = () => {
    if (items && items.length > 0) {
      blocks.push({ kind: 'list', items: items.map((parts) => parseInline(parts.join(' '))) });
    }
    items = null;
  };

  for (const line of lines(body)) {
    if (line.trim() === '') {
      // A blank line ends a paragraph; a list goes on if another item follows.
      endParagraph();
      continue;
    }
    if (LINK_DEF.test(line)) continue;
    const heading = HEADING.exec(line);
    if (heading) {
      endParagraph();
      endList();
      blocks.push({ kind: 'heading', text: parseInline(heading[1] ?? '') });
      continue;
    }
    const item = ITEM.exec(line);
    if (item) {
      endParagraph();
      items ??= [];
      items.push([(item[1] ?? '').trim()]);
      continue;
    }
    const open: string[][] | null = items;
    if (open !== null && open.length > 0 && paragraph.length === 0 && CONTINUATION.test(line)) {
      open[open.length - 1]!.push(line.trim());
      continue;
    }
    endList();
    paragraph.push(line.trim());
  }
  endParagraph();
  endList();
  return blocks;
}
