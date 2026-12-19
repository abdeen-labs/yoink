// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// Third-party licenses of a Yoink build.
//
//   node scripts/licenses.mjs --self-test
//       Runs the license-expression evaluator's test cases.
//   node scripts/licenses.mjs --out <file> [--notices <file>]
//       Collects every third-party package that ships in yoinkd.exe or yoink.exe, applies the
//       license policy, checks THIRD_PARTY_NOTICES and writes THIRD_PARTY_LICENSES.txt to <file>.
//   node scripts/licenses.mjs --check [--notices <file>]
//       Policy and THIRD_PARTY_NOTICES check only; writes nothing.
//   --list   also prints the package table and a count per license expression.
//
// Rust: `cargo metadata --locked --offline` for x86_64-pc-windows-msvc, the resolve graph walked
// from yoink-daemon and yoink-ui along normal dependencies (workspace members are walked through
// but not listed). JavaScript: the `dependencies` of apps/ui/package.json with their transitive
// dependencies, svelte (its runtime is compiled into the bundle), and every package the
// production bundle really contains, found by running the project's own Vite build in memory
// (nothing is written). Needs apps/ui/node_modules (npm ci). Never touches the network.
// Exit code 0 on success, 1 on any policy, check or collection failure.
//
// Plain Node (no npm packages): it handles the multi-megabyte `cargo metadata` JSON directly.

import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const UI = path.join(ROOT, 'apps', 'ui');
const TARGET = 'x86_64-pc-windows-msvc';
const SHIPPED_CRATES = ['yoink-daemon', 'yoink-ui'];

// Components in the binaries that are not packages of either ecosystem, so no package directory
// carries their license text. A person adds each text at `file` (relative to the repository; the
// directory can be replaced by YOINK_LICENSE_TEXTS_DIR, used by the self-test). Never written by
// this script.
const NON_PACKAGE_COMPONENTS = [
  {
    short: 'WebView2 SDK',
    name: 'Microsoft Edge WebView2 SDK static loader (WebView2LoaderStatic.lib)',
    copyright: 'Microsoft Corporation',
    binary: 'yoink.exe (linked in through the webview2-com-sys crate)',
    published: 'the Microsoft.Web.WebView2 NuGet package, file LICENSE.txt',
    file: 'scripts/license-texts/webview2-sdk.txt',
  },
];

function componentTextPath(c) {
  const dir = process.env.YOINK_LICENSE_TEXTS_DIR;
  return dir ? path.join(dir, path.basename(c.file)) : path.join(ROOT, ...c.file.split('/'));
}

/** Section lines for the non-package components and the warnings for missing texts. */
function componentSection(components) {
  const L = [];
  const warnings = [];
  const h = 'Components that are not packages';
  L.push(h, '-'.repeat(h.length), '');
  for (const c of components) {
    L.push(c.name, `    Contained in: ${c.binary}`, `    Copyright:    ${c.copyright}`, '');
    const p = componentTextPath(c);
    if (fs.existsSync(p)) {
      L.push(fs.readFileSync(p, 'utf8').replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n').replace(/\n+$/, ''), '');
    } else {
      L.push(`The license text of this component has not been added yet: it is published in ${c.published}, and belongs in ${c.file}.`, '');
      warnings.push(`${c.short} license text not added (put LICENSE.txt from ${c.published.replace(/, file LICENSE\.txt$/, '')} at ${c.file})`);
    }
  }
  return { lines: L, warnings };
}

// ---------------------------------------------------------------------------------------------
// License policy

export const ALLOWED = new Set([
  'MIT',
  'MIT-0',
  'Apache-2.0',
  'Apache-2.0 WITH LLVM-exception',
  'BSD-2-Clause',
  'BSD-3-Clause',
  'ISC',
  'Zlib',
  '0BSD',
  'Unicode-3.0',
  'Unicode-DFS-2016',
  'CC0-1.0',
  'BSL-1.0',
  'Unlicense',
  'MPL-2.0',
  // A font license (Allo, D-47): it lets the font be bundled and redistributed with any program,
  // including an MPL-2.0 one, when shipped unmodified with its copyright notice and license text.
  'OFL-1.1',
]);

function tokenize(expr) {
  const tokens = [];
  const re = /\s*(\(|\)|\/|[A-Za-z0-9.+:-]+)/y;
  let pos = 0;
  const s = expr.trimEnd();
  while (pos < s.length) {
    re.lastIndex = pos;
    const m = re.exec(s);
    if (!m) throw new Error(`unexpected character at ${pos}: ${JSON.stringify(s.slice(pos))}`);
    tokens.push(m[1]);
    pos = re.lastIndex;
  }
  return tokens;
}

// Grammar (operators upper case, as SPDX requires; `/` is the legacy OR):
//   or   := and (("OR" | "/") and)*
//   and  := with ("AND" with)*
//   with := atom ("WITH" id)?
//   atom := id | "(" or ")"
function parse(expr) {
  if (typeof expr !== 'string' || expr.trim() === '') throw new Error('empty license expression');
  const t = tokenize(expr);
  let i = 0;
  const isOp = (x) => x === 'OR' || x === 'AND' || x === 'WITH' || x === '/' || x === '(' || x === ')';
  const id = () => {
    const x = t[i];
    if (x === undefined || isOp(x)) throw new Error(`expected a license identifier at token ${i + 1}`);
    i++;
    return x;
  };
  const atom = () => {
    if (t[i] === '(') {
      i++;
      const e = or();
      if (t[i] !== ')') throw new Error('missing )');
      i++;
      return e;
    }
    return { id: id() };
  };
  const withE = () => {
    const a = atom();
    if (t[i] === 'WITH') {
      i++;
      if (!a.id) throw new Error('WITH must follow a license identifier');
      return { id: `${a.id} WITH ${id()}` };
    }
    return a;
  };
  const and = () => {
    const parts = [withE()];
    while (t[i] === 'AND') {
      i++;
      parts.push(withE());
    }
    return parts.length === 1 ? parts[0] : { and: parts };
  };
  const or = () => {
    const parts = [and()];
    while (t[i] === 'OR' || t[i] === '/') {
      i++;
      parts.push(and());
    }
    return parts.length === 1 ? parts[0] : { or: parts };
  };
  const e = or();
  if (i !== t.length) throw new Error(`unexpected ${JSON.stringify(t[i])}`);
  return e;
}

function satisfiable(node) {
  if (node.id !== undefined) return ALLOWED.has(node.id);
  if (node.and) return node.and.every(satisfiable);
  return node.or.some(satisfiable);
}

/** `{ ok: true }` or `{ ok: false, reason }`. */
export function evaluate(expr) {
  let tree;
  try {
    tree = parse(expr);
  } catch (e) {
    return { ok: false, reason: `cannot parse license expression ${JSON.stringify(expr ?? null)}: ${e.message}` };
  }
  if (!satisfiable(tree)) return { ok: false, reason: `license ${JSON.stringify(expr)} is not satisfiable from the allow-list` };
  return { ok: true };
}

function selfTest() {
  const cases = [
    ['MIT OR Apache-2.0', true],
    ['(MIT OR Apache-2.0) AND Unicode-3.0', true],
    ['GPL-3.0-only', false],
    ['MIT OR GPL-2.0', true],
    ['MIT AND GPL-2.0', false],
    ['LGPL-2.1-or-later', false],
    ['', false],
    ['Apache-2.0 WITH LLVM-exception OR MIT', true],
    // Further cases.
    ['MIT/Apache-2.0', true],
    ['Apache-2.0 / MIT', true],
    ['Unlicense/MIT', true],
    ['BSD-3-Clause AND MIT', true],
    ['MIT OR Apache-2.0 OR LGPL-2.1-or-later', true],
    ['(Apache-2.0 OR MIT) AND BSD-3-Clause', true],
    ['(MIT OR GPL-3.0-only) AND (LGPL-2.1-only OR Zlib)', true],
    ['(MIT OR GPL-3.0-only) AND (LGPL-2.1-only OR GPL-2.0)', false],
    ['MIT AND (GPL-2.0 OR (Apache-2.0 AND ISC))', true],
    ['MIT AND (GPL-2.0 OR (Apache-2.0 AND SSPL-1.0))', false],
    ['GPL-2.0 WITH LLVM-exception', false],
    ['Apache-2.0 WITH Classpath-exception-2.0', false],
    ['MIT WITH LLVM-exception', false],
    ['Apache-2.0+', false],
    ['mit', false],
    ['MIT or Apache-2.0', false],
    ['MIT OR', false],
    ['OR MIT', false],
    ['(MIT', false],
    ['MIT)', false],
    ['MIT Apache-2.0', false],
    ['()', false],
    ['   ', false],
    [null, false],
    [undefined, false],
    ['SEE LICENSE IN LICENSE.txt', false],
    ['UNLICENSED', false],
    ['MIT, Apache-2.0', false],
    ['  MIT  ', true],
    ['OFL-1.1', true],
  ];
  let failed = 0;
  for (const [expr, want] of cases) {
    const got = evaluate(expr);
    const pass = got.ok === want;
    if (!pass) failed++;
    console.log(`  ${pass ? 'ok  ' : 'FAIL'} ${JSON.stringify(expr ?? null).padEnd(55)} -> ${got.ok ? 'allowed' : 'rejected'}${pass ? '' : ` (expected ${want ? 'allowed' : 'rejected'})`}`);
  }
  // Non-package components: text present and text missing, in a temporary directory.
  const saved = process.env.YOINK_LICENSE_TEXTS_DIR;
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'yoink-licenses-selftest-'));
  let total = cases.length + 2;
  try {
    process.env.YOINK_LICENSE_TEXTS_DIR = tmp;
    const c = NON_PACKAGE_COMPONENTS[0];
    const missing = componentSection([c]);
    const okMissing = missing.warnings.length === 1 && missing.lines.join('\n').includes('has not been added yet');
    if (!okMissing) failed++;
    console.log(`  ${okMissing ? 'ok  ' : 'FAIL'} component text missing -> one warning, section says so`);
    fs.writeFileSync(path.join(tmp, path.basename(c.file)), 'SELF-TEST LICENSE TEXT\r\nline 2\r\n');
    const present = componentSection([c]);
    const okPresent = present.warnings.length === 0 && present.lines.join('\n').includes('SELF-TEST LICENSE TEXT\nline 2') && !present.lines.join('\n').includes('not been added');
    if (!okPresent) failed++;
    console.log(`  ${okPresent ? 'ok  ' : 'FAIL'} component text present -> text included, no warning`);
  } finally {
    if (saved === undefined) delete process.env.YOINK_LICENSE_TEXTS_DIR;
    else process.env.YOINK_LICENSE_TEXTS_DIR = saved;
    fs.rmSync(tmp, { recursive: true, force: true });
  }
  console.log(`licenses self-test: ${total - failed} of ${total} cases passed`);
  return failed === 0;
}

// ---------------------------------------------------------------------------------------------
// Collection

// OFL: fonts under the SIL Open Font License ship their license as OFL.txt.
const LICENSE_FILE = /^(LICEN[CS]E|COPYING|NOTICE|UNLICENSE|COPYRIGHT|OFL)/i;

/** Top-level license files of a package directory, sorted by name. */
function licenseFiles(dir) {
  let names;
  try {
    names = fs.readdirSync(dir, { withFileTypes: true });
  } catch {
    return [];
  }
  return names
    .filter((d) => d.isFile() && LICENSE_FILE.test(d.name))
    .map((d) => d.name)
    .sort(cmp)
    .map((name) => ({ name, text: normalize(fs.readFileSync(path.join(dir, name), 'utf8')) }));
}

function normalize(text) {
  return text.replace(/^﻿/, '').replace(/\r\n?/g, '\n').replace(/[ \t]+$/gm, '').replace(/\n+$/, '') + '\n';
}

function cmp(a, b) {
  return a < b ? -1 : a > b ? 1 : 0;
}

function cmpVersion(a, b) {
  const pa = a.split(/[.+-]/);
  const pb = b.split(/[.+-]/);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const x = pa[i] ?? '';
    const y = pb[i] ?? '';
    const nx = /^\d+$/.test(x);
    const ny = /^\d+$/.test(y);
    if (nx && ny && Number(x) !== Number(y)) return Number(x) - Number(y);
    if (x !== y) return cmp(x, y);
  }
  return 0;
}

function rustPackages() {
  let json;
  try {
    json = execFileSync(
      'cargo',
      ['metadata', '--format-version', '1', '--locked', '--offline', '--filter-platform', TARGET],
      { cwd: ROOT, maxBuffer: 1 << 30, encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] },
    );
  } catch (e) {
    throw new Error(`cargo metadata failed: ${e.message}`);
  }
  const meta = JSON.parse(json);
  const byId = new Map(meta.packages.map((p) => [p.id, p]));
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
  const members = new Set(meta.workspace_members);

  // Walk from the shipped binaries along normal (not dev, not build) dependencies.
  const roots = SHIPPED_CRATES.map((name) => {
    const p = meta.packages.find((x) => x.name === name && members.has(x.id));
    if (!p) throw new Error(`workspace member ${name} not found in cargo metadata`);
    return p.id;
  });
  const seen = new Set();
  const stack = [...roots];
  while (stack.length) {
    const id = stack.pop();
    if (seen.has(id)) continue;
    seen.add(id);
    for (const d of nodes.get(id)?.deps ?? []) {
      if (d.dep_kinds.some((k) => k.kind === null)) stack.push(d.pkg);
    }
  }
  const shipped = [...seen]
    .filter((id) => !members.has(id))
    .map((id) => byId.get(id))
    .map((p) => ({
      eco: 'rust',
      name: p.name,
      version: p.version,
      license: p.license ?? null,
      url: p.repository || p.homepage || `https://crates.io/crates/${p.name}`,
      authors: p.authors ?? [],
      files: licenseFiles(path.dirname(p.manifest_path)),
    }));

  // Direct dependencies: every crate named in a member's manifest that is not a member, with the
  // version the lock file resolves it to (all kinds: normal, build and dev).
  const direct = new Map();
  for (const id of members) {
    const pkg = byId.get(id);
    const node = nodes.get(id);
    for (const dep of pkg.dependencies) {
      if (dep.path) continue;
      const resolved = (node?.deps ?? []).map((d) => byId.get(d.pkg)).find((p) => p.name === dep.name);
      if (!resolved || members.has(resolved.id)) continue;
      direct.set(`${resolved.name}@${resolved.version}`, { name: resolved.name, version: resolved.version, license: resolved.license ?? null });
    }
  }
  return { shipped, direct: [...direct.values()] };
}

function readJson(file) {
  return JSON.parse(fs.readFileSync(file, 'utf8'));
}

function npmDir(name) {
  return path.join(UI, 'node_modules', ...name.split('/'));
}

/** Package names (sorted) of every node_modules module in the production build's module graph. */
async function bundledNpmPackages() {
  const req = createRequire(path.join(UI, 'package.json'));
  const vitePkgFile = req.resolve('vite/package.json');
  const vitePkg = readJson(vitePkgFile);
  const exp = vitePkg.exports?.['.'];
  const entry = typeof exp === 'string' ? exp : exp?.import?.default ?? exp?.import ?? exp?.default;
  if (typeof entry !== 'string') throw new Error('cannot find the entry point of vite');
  const vite = await import(pathToFileURL(path.join(path.dirname(vitePkgFile), entry)).href);

  // Every module of the production module graph, including modules whose code the bundler
  // then removes entirely (esm-env, whose constants are inlined): listing them is the safe side.
  const ids = new Set();
  const collector = {
    name: 'yoink-license-collector',
    buildEnd() {
      for (const id of this.getModuleIds()) ids.add(id);
    },
  };
  const cwd = process.cwd();
  try {
    process.chdir(UI);
    await vite.build({
      root: UI,
      configFile: path.join(UI, 'vite.config.ts'),
      mode: 'production',
      logLevel: 'silent',
      plugins: [collector],
      build: { write: false, emptyOutDir: false },
    });
  } finally {
    process.chdir(cwd);
  }
  if (ids.size === 0) throw new Error('the Vite build reported no modules');
  const names = new Set();
  for (const raw of ids) {
    const id = raw.replace(/^\0/, '').replace(/\\/g, '/').split('?')[0];
    const at = id.lastIndexOf('/node_modules/');
    if (at < 0) continue;
    const rest = id.slice(at + '/node_modules/'.length).split('/');
    names.add(rest[0].startsWith('@') ? `${rest[0]}/${rest[1]}` : rest[0]);
  }
  return [...names].sort(cmp);
}

async function npmPackages() {
  const pkg = readJson(path.join(UI, 'package.json'));
  const lock = readJson(path.join(UI, 'package-lock.json'));
  if (!fs.existsSync(path.join(UI, 'node_modules'))) throw new Error('apps/ui/node_modules is missing (run npm ci in apps/ui)');

  // Transitive closure of `dependencies`, resolved the way Node resolves them (nested
  // node_modules first), using the lock file's package table.
  const lockPkgs = lock.packages ?? {};
  const resolve = (fromKey, name) => {
    let base = fromKey;
    for (;;) {
      const key = base ? `${base}/node_modules/${name}` : `node_modules/${name}`;
      if (lockPkgs[key]) return key;
      if (!base) return null;
      const at = base.lastIndexOf('/node_modules/');
      base = at < 0 ? '' : base.slice(0, at);
    }
  };
  const keys = new Set();
  const stack = Object.keys(pkg.dependencies ?? {}).map((n) => {
    const k = resolve('', n);
    if (!k) throw new Error(`npm package ${n} is not in package-lock.json`);
    return k;
  });
  while (stack.length) {
    const k = stack.pop();
    if (keys.has(k)) continue;
    keys.add(k);
    for (const n of Object.keys(lockPkgs[k].dependencies ?? {})) {
      const d = resolve(k, n);
      if (!d) throw new Error(`npm package ${n} (needed by ${k}) is not in package-lock.json`);
      stack.push(d);
    }
  }
  const declared = new Set([...keys].map((k) => k.slice(k.lastIndexOf('node_modules/') + 'node_modules/'.length)));
  declared.add('svelte');
  const bundled = await bundledNpmPackages();
  const extra = bundled.filter((n) => !declared.has(n));
  const names = [...new Set([...declared, ...bundled])].sort(cmp);

  const shipped = names.map((name) => {
    const dir = npmDir(name);
    const file = path.join(dir, 'package.json');
    if (!fs.existsSync(file)) throw new Error(`npm package ${name} is not installed in apps/ui/node_modules`);
    const p = readJson(file);
    const repo = typeof p.repository === 'string' ? p.repository : p.repository?.url;
    const author = typeof p.author === 'string' ? p.author : p.author?.name;
    return {
      eco: 'npm',
      name,
      version: p.version,
      license: typeof p.license === 'string' ? p.license : null,
      url: cleanUrl(repo) || p.homepage || `https://www.npmjs.com/package/${name}`,
      authors: author ? [author] : [],
      files: licenseFiles(dir),
    };
  });
  // Direct npm dependencies for the notices check: package.json's dependencies and
  // devDependencies, and every package that ships.
  const directNames = new Set([...Object.keys(pkg.dependencies ?? {}), ...Object.keys(pkg.devDependencies ?? {}), ...names]);
  const direct = [...directNames].sort(cmp).map((name) => {
    const p = readJson(path.join(npmDir(name), 'package.json'));
    return { name, version: p.version, license: typeof p.license === 'string' ? p.license : null };
  });
  return { shipped, direct, bundled, extra };
}

function cleanUrl(u) {
  if (!u) return '';
  return u
    .replace(/^git\+/, '')
    .replace(/^git:\/\//, 'https://')
    .replace(/^github:/, 'https://github.com/')
    .replace(/^([\w.-]+\/[\w.-]+)$/, 'https://github.com/$1')
    .replace(/\.git$/, '');
}

// ---------------------------------------------------------------------------------------------
// Checks

function policyErrors(packages) {
  const errors = [];
  for (const p of packages) {
    const r = evaluate(p.license);
    if (!r.ok) errors.push(`${p.eco} ${p.name} ${p.version}: ${r.reason}`);
  }
  return errors;
}

/**
 * Entries of the "Rust crates" and "npm packages" sections of THIRD_PARTY_NOTICES. The "Fonts"
 * section lists npm packages too (allo-font), so it counts as npm.
 */
function parseNotices(text) {
  const lines = text.replace(/\r\n?/g, '\n').split('\n');
  const out = { rust: new Map(), npm: new Map() };
  let section = null;
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (/^-{3,}$/.test(lines[i + 1] ?? '')) {
      section = /^Rust crates/.test(line) ? 'rust' : /^(npm packages|Fonts)/.test(line) ? 'npm' : null;
      continue;
    }
    if (!section) continue;
    const m = /^(\S+) (\d\S*)(?: \(.*\))?$/.exec(line);
    const l = /^\s+License:\s+(.+?)\s*$/.exec(lines[i + 1] ?? '');
    if (m && l) {
      const list = out[section].get(m[1]) ?? [];
      list.push({ version: m[2], license: l[1] });
      out[section].set(m[1], list);
    }
  }
  return out;
}

function noticeErrors(noticesFile, rustDirect, npmDirect) {
  const errors = [];
  const notices = parseNotices(fs.readFileSync(noticesFile, 'utf8'));
  const check = (eco, label, deps) => {
    for (const d of deps) {
      const entries = notices[eco].get(d.name);
      if (!entries) {
        errors.push(`missing: ${label} ${d.name} ${d.version} (${d.license ?? 'no license'})`);
      } else if (!entries.some((e) => e.version === d.version)) {
        errors.push(`stale: ${label} ${d.name}: notices say ${entries.map((e) => e.version).join(', ')}, the build uses ${d.version}`);
      } else if (!entries.some((e) => e.version === d.version && e.license === d.license)) {
        errors.push(`stale: ${label} ${d.name} ${d.version}: notices say license ${JSON.stringify(entries[0].license)}, the package declares ${JSON.stringify(d.license)}`);
      }
    }
  };
  check('rust', 'crate', rustDirect);
  check('npm', 'npm package', npmDirect);
  return errors;
}

// ---------------------------------------------------------------------------------------------
// Output

function workspaceVersion() {
  const toml = fs.readFileSync(path.join(ROOT, 'Cargo.toml'), 'utf8').replace(/\r\n?/g, '\n');
  const sec = /^\[workspace\.package\]\n([\s\S]*?)(?:^\[|(?![\s\S]))/m.exec(toml);
  const v = sec && /^version\s*=\s*"([^"]+)"/m.exec(sec[1]);
  if (!v) throw new Error('no version in [workspace.package] of Cargo.toml');
  return v[1];
}

function render(packages) {
  const version = workspaceVersion();
  const sorted = [...packages].sort(
    (a, b) => cmp(a.eco === 'rust' ? 0 : 1, b.eco === 'rust' ? 0 : 1) || cmp(a.name, b.name) || cmpVersion(a.version, b.version),
  );
  const hash = (t) => createHash('sha256').update(t, 'utf8').digest('hex');
  const apache = normalize(fs.readFileSync(path.join(ROOT, 'scripts', 'license-texts', 'apache-2.0.txt'), 'utf8'));
  const apacheHash = hash(apache);

  // Distinct texts in order of first use.
  const texts = new Map();
  const use = (t, label) => {
    const h = hash(t);
    if (!texts.has(h)) texts.set(h, { text: t, users: [] });
    texts.get(h).users.push(label);
    return h;
  };
  const noFiles = [];
  for (const p of sorted) {
    if (p.files.length === 0) noFiles.push(p);
    for (const f of p.files) use(f.text, `${p.name} ${p.version} (${f.name})`);
  }
  const L = [];
  const rule = (ch, s) => ch.repeat(s.length);
  const title = `Yoink ${version}: third-party licenses`;
  L.push(title, rule('=', title), '');
  L.push(
    'Yoink is licensed under the Mozilla Public License, version 2.0 (see LICENSE and NOTICE).',
    'yoinkd.exe and yoink.exe contain the third-party components listed below, each under its own',
    'license. Where a component offers a choice of licenses, Yoink uses it under one of them that',
    'is compatible with MPL-2.0. This file is generated by scripts/licenses.mjs from Cargo.lock,',
    "apps/ui/package-lock.json and each package's own files. ffmpeg.exe, when included, is a",
    'separate program under its own license: see FFMPEG-LICENSE.txt and THIRD_PARTY_NOTICES.',
    '',
  );
  const rust = sorted.filter((p) => p.eco === 'rust');
  const npm = sorted.filter((p) => p.eco === 'npm');
  const table = (heading, list) => {
    L.push(heading, rule('-', heading), '');
    for (const p of list) {
      L.push(`${p.name} ${p.version}`, `    License: ${p.license}`, `    Source:  ${p.url}`);
    }
    L.push('');
  };
  const rustHeading = `Rust crates (${rust.length})`;
  L.push(rustHeading, rule('-', rustHeading), '');
  L.push('The crates of yoinkd.exe and yoink.exe. The list includes build-time crates (procedural macros', 'and their dependencies) whose code is not in the binaries.', '');
  for (const p of rust) L.push(`${p.name} ${p.version}`, `    License: ${p.license}`, `    Source:  ${p.url}`);
  L.push('');
  table(`npm packages (${npm.length}, compiled into the user interface bundle inside yoink.exe)`, npm);

  if (noFiles.length) {
    const h = 'Components that ship no license file';
    L.push(h, rule('-', h), '');
    L.push('These packages declare their license in their metadata only. The standard text of each');
    L.push('license applies; the Apache License 2.0 text is included below.', '');
    for (const p of noFiles) {
      L.push(`${p.name} ${p.version} (${p.eco})`, `    License: ${p.license}`);
      L.push(`    Authors: ${p.authors.length ? p.authors.join('; ') : '(not stated)'}`);
      if (/Apache-2\.0/.test(p.license ?? '')) use(apache, `${p.name} ${p.version} (no license file; Apache-2.0)`);
    }
    L.push('');
  }
  const comp = componentSection(NON_PACKAGE_COMPONENTS);
  L.push(...comp.lines);

  if (!texts.has(apacheHash)) use(apache, 'Components that Yoink uses under the Apache License 2.0');

  const h = `License texts (${texts.size} distinct)`;
  L.push(h, rule('-', h), '');
  let n = 0;
  for (const { text, users } of texts.values()) {
    n++;
    L.push(`=== Text ${n} of ${texts.size} ===`, 'Applies to:');
    for (const u of users) L.push(`    ${u}`);
    L.push('', text.replace(/\n$/, ''), '');
  }
  return { text: L.join('\n').replace(/\n+$/, '') + '\n', warnings: comp.warnings };
}

// ---------------------------------------------------------------------------------------------
// Main

async function main(argv) {
  const opt = { notices: path.join(ROOT, 'THIRD_PARTY_NOTICES') };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--self-test') opt.selfTest = true;
    else if (a === '--check') opt.check = true;
    else if (a === '--list') opt.list = true;
    else if (a === '--out') opt.out = argv[++i];
    else if (a === '--notices') opt.notices = argv[++i];
    else throw new Error(`unknown argument ${a}`);
  }
  if (opt.selfTest) return selfTest() ? 0 : 1;
  if (!opt.out && !opt.check) {
    console.log('usage: node scripts/licenses.mjs --self-test | --check | --out <file>  [--notices <file>] [--list]');
    return 1;
  }
  if (!selfTest()) return 1;

  const rust = rustPackages();
  const npm = await npmPackages();
  const all = [...rust.shipped, ...npm.shipped];
  console.log(`licenses: ${rust.shipped.length} Rust crates, ${npm.shipped.length} npm packages ship`);
  console.log(`licenses: npm packages found in the bundle: ${npm.bundled.join(', ')}`);
  if (npm.extra.length) console.log(`licenses: in the bundle beyond package.json dependencies and svelte: ${npm.extra.join(', ')}`);

  if (opt.list) {
    for (const p of all) console.log(`  ${p.eco.padEnd(4)} ${`${p.name} ${p.version}`.padEnd(48)} ${p.license}  [${p.files.map((f) => f.name).join(', ') || 'no license file'}]`);
    const counts = new Map();
    for (const p of all) counts.set(p.license, (counts.get(p.license) ?? 0) + 1);
    console.log('licenses: expressions');
    for (const [l, c] of [...counts].sort((a, b) => b[1] - a[1] || cmp(String(a[0]), String(b[0])))) console.log(`  ${String(c).padStart(4)}  ${l}`);
  }

  let failed = false;
  const pol = policyErrors(all);
  if (pol.length) {
    failed = true;
    console.log(`licenses: POLICY FAILED for ${pol.length} package(s):`);
    for (const e of pol) console.log(`  ${e}`);
  } else {
    console.log('licenses: policy OK (every license expression is satisfiable from the allow-list)');
  }
  const not = noticeErrors(opt.notices, rust.direct, npm.direct);
  if (not.length) {
    failed = true;
    console.log(`licenses: ${path.basename(opt.notices)} is missing or stale for ${not.length} dependency(ies):`);
    for (const e of not) console.log(`  ${e}`);
  } else {
    console.log(`licenses: ${path.basename(opt.notices)} lists every direct dependency (${rust.direct.length} crates, ${npm.direct.length} npm packages) with current version and license`);
  }
  if (failed) return 1;

  if (opt.out) {
    const { text, warnings } = render(all);
    for (const w of warnings) console.log(`warning: ${w}`);
    fs.mkdirSync(path.dirname(path.resolve(opt.out)), { recursive: true });
    fs.writeFileSync(opt.out, text, 'utf8');
    const sha = createHash('sha256').update(text, 'utf8').digest('hex');
    console.log(`licenses: wrote ${opt.out} (${Buffer.byteLength(text)} bytes, sha256 ${sha})`);
  }
  return 0;
}

main(process.argv.slice(2)).then(
  (code) => process.exit(code),
  (e) => {
    console.error(`licenses: FAILED: ${e.message}`);
    process.exit(1);
  },
);
