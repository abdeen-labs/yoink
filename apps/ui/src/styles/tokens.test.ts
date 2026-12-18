// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Checks of the design tokens (docs/ui-spec.md section 2), run by `npm run check` with Node's
// type stripping. Over every .svelte, .ts and .css file under src plus index.html:
//   1. every `var(--name` read is defined in tokens.css or a view token file, set in the same
//      file, or on READ_ALLOWED;
//   2. every name a token file defines is used: read with `var(--name`, or named in a quoted
//      string (`tokenPx('--name')`, `size="--name"`), by a file that is not a test; a token
//      read only by another token counts only if that one is used; names built at run time
//      are covered by RUNTIME_PREFIXES;
//   3. no view token file redefines a name tokens.css defines;
//   4. shared components (src/lib/ui, src/shell) load no view token file, except the four
//      settings pieces, which load tokens-settings.css.

// The project has no Node type definitions (tsc checks this file too), so the two Node modules
// are loaded by name and given the little shape used here.
interface Fs {
  readFileSync(path: URL, encoding: 'utf8'): string;
  readdirSync(path: URL, options: { withFileTypes: true }): { name: string; isDirectory(): boolean }[];
}
const fsName = 'node:fs';
const fs = (await import(fsName)) as Fs;

let checks = 0;
const failures: string[] = [];

function check(ok: boolean, what: string): void {
  checks++;
  if (!ok) failures.push(what);
}

const SRC = new URL('../', import.meta.url);
const UI = new URL('../../', import.meta.url);
const THIS_FILE = 'styles/tokens.test.ts';

const SHARED_TOKENS = 'styles/tokens.css';
const VIEW_TOKENS = ['styles/tokens-clips.css', 'styles/tokens-editor.css', 'styles/tokens-settings.css'];

// Rule 1: names read with var() that are set by another file at run time, so no token file and
// no declaration in the reading file defines them.
const READ_ALLOWED: Record<string, string> = {};

// Rule 2: names put together at run time, such as `var(--track-${role})`. A name made of one of
// these prefixes and one more word (`--track-game`, not `--track-badge-s`) counts as used while
// some file still builds a name from the prefix.
const RUNTIME_PREFIXES: Record<string, string> = {
  '--track-': 'AudioLaneHeader.svelte reads a lane\'s colour as `var(--track-${role})`.',
};

// Rule 4: the only shared components that load a view token file (ui-spec 2).
const SETTINGS_PIECES = ['lib/ui/SettingRow.svelte', 'lib/ui/AppList.svelte', 'lib/ui/ReadoutTable.svelte', 'lib/ui/HotkeyField.svelte'];

// --- Files ---------------------------------------------------------------------------------

interface Source {
  /** Path relative to src (index.html is `../index.html`). */
  path: string;
  /** Text without comments. */
  text: string;
}

function stripComments(path: string, raw: string): string {
  let text = raw.replace(/\/\*[\s\S]*?\*\//g, ' ');
  if (path.endsWith('.svelte') || path.endsWith('.html')) text = text.replace(/<!--[\s\S]*?-->/g, ' ');
  if (!path.endsWith('.css')) text = text.replace(/^\s*\/\/.*$/gm, ' ');
  return text;
}

function walk(dir: URL, rel: string, out: Source[]): void {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const path = rel + entry.name;
    if (entry.isDirectory()) {
      walk(new URL(entry.name + '/', dir), path + '/', out);
    } else if (/\.(svelte|ts|css)$/.test(entry.name)) {
      out.push({ path, text: stripComments(path, fs.readFileSync(new URL(entry.name, dir), 'utf8')) });
    }
  }
}

const sources: Source[] = [];
walk(SRC, '', sources);
sources.push({ path: '../index.html', text: stripComments('index.html', fs.readFileSync(new URL('index.html', UI), 'utf8')) });

function source(path: string): Source {
  const found = sources.find((s) => s.path === path);
  if (!found) throw new Error(`tokens: ${path} not found`);
  return found;
}

// --- Definitions ---------------------------------------------------------------------------

const NAME = '--[A-Za-z0-9_-]+';

interface Definition {
  file: string;
  /** The names its value reads. */
  reads: string[];
}

/** The custom properties a token file defines, each with the names its value reads. */
function definitions(path: string): Map<string, Definition> {
  const defs = new Map<string, Definition>();
  const re = new RegExp(`(?:^|[{;\\s])(${NAME})\\s*:([^;}]*)`, 'g');
  for (const m of source(path).text.matchAll(re)) {
    const name = m[1] ?? '';
    const reads = [...(m[2] ?? '').matchAll(new RegExp(`var\\(\\s*(${NAME})`, 'g'))].map((r) => r[1] ?? '');
    check(!defs.has(name), `${path}: ${name} is defined twice`);
    defs.set(name, { file: path, reads });
  }
  return defs;
}

const shared = definitions(SHARED_TOKENS);
const all = new Map(shared);
for (const path of VIEW_TOKENS) {
  for (const [name, def] of definitions(path)) {
    // 3. A view's file never redefines a shared name.
    check(!shared.has(name), `${path} redefines ${name}, which tokens.css defines`);
    all.set(name, def);
  }
}
const tokenFiles = new Set([SHARED_TOKENS, ...VIEW_TOKENS]);

// --- 1. Every var() read is defined --------------------------------------------------------

/** Names a file sets for itself: `--name:` declarations, `style:--name=`, `setProperty('--name'`. */
function localNames(text: string): Set<string> {
  const names = new Set<string>();
  for (const m of text.matchAll(new RegExp(`(${NAME})\\s*:`, 'g'))) names.add(m[1] ?? '');
  for (const m of text.matchAll(new RegExp(`style:(${NAME})`, 'g'))) names.add(m[1] ?? '');
  for (const m of text.matchAll(new RegExp(`setProperty\\(\\s*['"\`](${NAME})['"\`]`, 'g'))) names.add(m[1] ?? '');
  return names;
}

const readRe = new RegExp(`var\\(\\s*(${NAME})(?![A-Za-z0-9_-])`, 'g');
const runtimeRe = new RegExp(`var\\(\\s*${NAME}\\$\\{`, 'g');
for (const s of sources) {
  if (s.path === THIS_FILE) continue;
  const local = localNames(s.text);
  // A name put together at run time is checked by rule 2's prefix list instead.
  const text = s.text.replace(runtimeRe, '');
  for (const m of text.matchAll(readRe)) {
    const name = m[1] ?? '';
    check(
      all.has(name) || local.has(name) || name in READ_ALLOWED,
      `${s.path} reads var(${name}), which no token file defines and the file does not set`,
    );
  }
}

for (const name of Object.keys(READ_ALLOWED)) {
  check(!all.has(name), `READ_ALLOWED lists ${name}, which a token file defines`);
}

// --- 2. Every defined name is used ---------------------------------------------------------

// Uses outside the token files' own definitions: var() reads and quoted names.
const used = new Set<string>();
const quotedRe = new RegExp(`['"\`](${NAME})['"\`]`, 'g');
for (const s of sources) {
  // A name only a test mentions is not used by the app.
  if (s.path.endsWith('.test.ts')) continue;
  let text = s.text;
  // Inside a token file only what is outside the definitions counts (such as @font-face);
  // a definition's own reads are followed below.
  if (tokenFiles.has(s.path)) text = text.replace(new RegExp(`(?:^|[{;\\s])${NAME}\\s*:[^;}]*`, 'g'), ' ');
  for (const m of text.matchAll(readRe)) used.add(m[1] ?? '');
  for (const m of text.matchAll(quotedRe)) used.add(m[1] ?? '');
}

for (const [prefix, why] of Object.entries(RUNTIME_PREFIXES)) {
  const built = sources.some((s) => !s.path.endsWith('.test.ts') && s.text.includes(`${prefix}\${`));
  check(built, `RUNTIME_PREFIXES lists ${prefix} (${why}), but no file builds a name from it`);
  if (built) {
    for (const name of all.keys()) if (name.startsWith(prefix) && /^[A-Za-z0-9_]+$/.test(name.slice(prefix.length))) used.add(name);
  }
}

// A token read by a used token is used; repeat until nothing changes.
const pending = [...used];
while (pending.length > 0) {
  const name = pending.pop() ?? '';
  for (const read of all.get(name)?.reads ?? []) {
    if (!used.has(read)) {
      used.add(read);
      pending.push(read);
    }
  }
}

for (const [name, def] of all) check(used.has(name), `${def.file}: ${name} is defined but nothing uses it`);

// --- 4. Shared components load shared tokens only ------------------------------------------

for (const s of sources) {
  if (!s.path.startsWith('lib/ui/') && !s.path.startsWith('shell/')) continue;
  check(!/tokens-(clips|editor)\.css/.test(s.text), `${s.path} loads a view token file (clips or editor)`);
  if (!SETTINGS_PIECES.includes(s.path)) {
    check(!/tokens-settings\.css/.test(s.text), `${s.path} loads tokens-settings.css, which only the settings pieces may`);
  }
}

if (failures.length > 0) {
  throw new Error(`tokens: ${failures.length} of ${checks} checks failed:\n  ${failures.join('\n  ')}`);
}
console.log(`tokens: ${checks} checks passed`);
