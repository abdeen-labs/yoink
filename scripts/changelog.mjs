// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The changelog flow (D-57). CHANGELOG.md is the one place where what changed is written down;
// everything else is made from it:
//
//   node scripts/changelog.mjs check
//       Checks the form of CHANGELOG.md and that it agrees with the version numbers in the
//       repository, then runs this script's own tests. Part of the gate (scripts/check.ps1).
//   node scripts/changelog.mjs notes <version | unreleased>
//       Prints one version's section: its release notes.
//   node scripts/changelog.mjs release <version> [--date YYYY-MM-DD]
//       Starts a release: moves what is under "Unreleased" into a section for <version> and
//       writes <version> into Cargo.toml, Cargo.lock, apps/ui/package.json and
//       apps/ui/package-lock.json. Changes files only; it commits, tags and publishes nothing.
//   node scripts/changelog.mjs manifest --installer <exe> --signature <sig> --out <dir>
//       [--date <RFC 3339>]
//       Called by scripts/package.ps1. Checks the installer's update signature against the
//       public key compiled into yoink.exe, then writes <dir>/latest.json (what installed
//       copies of Yoink ask GitHub for) and <dir>/RELEASE-NOTES.md (the text of the GitHub
//       release).
//
// Plain Node, no npm packages. It never touches the network.

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { generateTestKey, verify } from './lib/minisign.mjs';

const ROOT = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const FILES = {
  changelog: path.join(ROOT, 'CHANGELOG.md'),
  cargoToml: path.join(ROOT, 'Cargo.toml'),
  cargoLock: path.join(ROOT, 'Cargo.lock'),
  packageJson: path.join(ROOT, 'apps', 'ui', 'package.json'),
  packageLock: path.join(ROOT, 'apps', 'ui', 'package-lock.json'),
  tauriConf: path.join(ROOT, 'apps', 'ui', 'src-tauri', 'tauri.conf.json'),
};

/**
 * The keys of this platform in latest.json. Tauri's updater looks for
 * `<os>-<arch>-<installer>` first (an installed copy knows it came from the NSIS installer) and
 * then for `<os>-<arch>` (a portable copy, which is only told about the version). Both name the
 * same installer.
 */
const PLATFORMS = ['windows-x86_64-nsis', 'windows-x86_64'];
const UNRELEASED = 'Unreleased';
const SECTION = /^## \[([^\]]+)\](?: - (\S+))?\s*$/;
const LINK = /^\[([^\]]+)\]:\s*(\S+)\s*$/;
const VERSION = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;

class Problem extends Error {}

const lf = (text) => text.replace(/\r\n/g, '\n');
const read = (file) => fs.readFileSync(file, 'utf8');
/** Writes `text` with the line ends the file had. */
function writeLike(file, before, text) {
  fs.writeFileSync(file, before.includes('\r\n') ? lf(text).replace(/\n/g, '\r\n') : text);
}

/** -1, 0 or 1 for two `x.y.z` versions. */
export function compareVersions(a, b) {
  const pa = a.split('.').map(Number);
  const pb = b.split('.').map(Number);
  for (let i = 0; i < 3; i++) {
    if (pa[i] !== pb[i]) return pa[i] < pb[i] ? -1 : 1;
  }
  return 0;
}

function validDate(text) {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(text)) return false;
  const d = new Date(`${text}T00:00:00Z`);
  return !Number.isNaN(d.getTime()) && d.toISOString().slice(0, 10) === text;
}

/**
 * Splits a changelog into its sections. Each section is `{ name, date, line, body }`: the text
 * in the brackets, the date after it (or null), the index of its `## ` line and the text below
 * it, trimmed. `links` are the reference lines (`[0.1.0]: https://...`) by name.
 */
export function parse(text) {
  const lines = lf(text).split('\n');
  const sections = [];
  const links = new Map();
  const preamble = [];
  let current = null;
  lines.forEach((line, i) => {
    const s = SECTION.exec(line);
    const l = s ? null : LINK.exec(line);
    if (s) {
      current = { name: s[1], date: s[2] ?? null, line: i, lines: [] };
      sections.push(current);
    } else if (l) {
      links.set(l[1], { url: l[2], line: i });
    } else if (current) {
      current.lines.push(line);
    } else {
      preamble.push(line);
    }
  });
  return {
    lines,
    preamble: preamble.join('\n'),
    links,
    sections: sections.map(({ name, date, line, lines: body }) => ({ name, date, line, body: body.join('\n').trim() })),
  };
}

/** Whether a section body says anything: a list entry or a line of prose. */
export function hasEntries(body) {
  return body.split('\n').some((l) => l.trim() !== '' && !l.startsWith('#'));
}

/** One section's body; `unreleased` in any case names the top section. Null when missing. */
export function notesFor(text, version) {
  const name = version.toLowerCase() === UNRELEASED.toLowerCase() ? UNRELEASED : version.replace(/^v/, '');
  return parse(text).sections.find((s) => s.name === name)?.body ?? null;
}

/**
 * Everything wrong with a changelog, as sentences. `version` is the version in Cargo.toml and
 * `repository` its repository address; each may be null to skip the checks that need it.
 */
export function problems(text, { version = null, repository = null } = {}) {
  const found = [];
  const doc = parse(text);
  if (!/^# Changelog\s*$/.test(doc.lines[0] ?? '')) found.push('the first line must be "# Changelog"');
  const [top, ...released] = doc.sections;
  if (!top || top.name !== UNRELEASED) {
    found.push(`the first section must be "## [${UNRELEASED}]"`);
    return found;
  }
  if (top.date !== null) found.push(`"## [${UNRELEASED}]" must have no date`);
  let previous = null;
  for (const s of released) {
    const where = `"## [${s.name}]" (line ${s.line + 1})`;
    if (!VERSION.test(s.name)) {
      found.push(`${where}: "${s.name}" is not a version like 1.2.3`);
      continue;
    }
    if (s.date === null || !validDate(s.date)) found.push(`${where} needs a date, as in "## [${s.name}] - 2026-12-18"`);
    if (!hasEntries(s.body)) found.push(`${where} is empty`);
    if (previous) {
      if (compareVersions(s.name, previous.name) >= 0) found.push(`${where} must be older than ${previous.name} above it`);
      if (s.date && previous.date && validDate(s.date) && validDate(previous.date) && s.date > previous.date) {
        found.push(`${where} is dated after ${previous.name} above it`);
      }
    }
    previous = s;
  }
  const versions = released.filter((s) => VERSION.test(s.name));
  if (version !== null) {
    if (versions.length === 0 || versions[0].name !== version) {
      found.push(`the newest released section must be the version in Cargo.toml, ${version}` +
        (versions[0] ? ` (it is ${versions[0].name})` : ''));
    }
  }
  if (repository !== null && versions.length > 0) {
    const want = new Map([[UNRELEASED, `${repository}/compare/v${versions[0].name}...HEAD`]]);
    versions.forEach((s, i) => {
      const older = versions[i + 1];
      want.set(s.name, older ? `${repository}/compare/v${older.name}...v${s.name}` : `${repository}/releases/tag/v${s.name}`);
    });
    for (const [name, url] of want) {
      const have = doc.links.get(name);
      if (!have) found.push(`the link line "[${name}]: ${url}" is missing at the end`);
      else if (have.url !== url) found.push(`the link line of [${name}] must be "${url}" (it is "${have.url}")`);
    }
    for (const name of doc.links.keys()) {
      if (!want.has(name)) found.push(`the link line "[${name}]: ..." names no section`);
    }
  }
  return found;
}

/**
 * The changelog with what is under "Unreleased" moved into a section for `version`, dated
 * `date`, and the link lines brought up to date. Throws a Problem when that cannot be done.
 */
export function released(text, version, date, repository) {
  if (!VERSION.test(version)) throw new Problem(`"${version}" is not a version like 1.2.3`);
  if (!validDate(date)) throw new Problem(`"${date}" is not a date like 2026-12-18`);
  const before = problems(text, { repository });
  if (before.length > 0) throw new Problem(`CHANGELOG.md is not in order:\n  ${before.join('\n  ')}`);
  const doc = parse(text);
  const [top, ...rest] = doc.sections;
  if (rest.some((s) => s.name === version)) throw new Problem(`CHANGELOG.md already has a section for ${version}`);
  const newest = rest[0];
  if (newest && compareVersions(version, newest.name) <= 0) {
    throw new Problem(`${version} is not newer than ${newest.name}, the newest version in CHANGELOG.md`);
  }
  if (newest?.date && date < newest.date) throw new Problem(`${date} is before ${newest.date}, the date of ${newest.name}`);
  if (!hasEntries(top.body)) throw new Problem(`there is nothing under "## [${UNRELEASED}]" to release`);

  const lines = [...doc.lines];
  const unreleasedLink = doc.links.get(UNRELEASED);
  const linkLines = [
    `[${UNRELEASED}]: ${repository}/compare/v${version}...HEAD`,
    newest ? `[${version}]: ${repository}/compare/v${newest.name}...v${version}` : `[${version}]: ${repository}/releases/tag/v${version}`,
  ];
  // The later line first, so the earlier index stays right.
  if (unreleasedLink) lines.splice(unreleasedLink.line, 1, ...linkLines);
  else lines.push(...linkLines);
  lines.splice(top.line, 1, `## [${UNRELEASED}]`, '', `## [${version}] - ${date}`);
  return lines.join('\n');
}

/** `[workspace.package]`'s version in the text of Cargo.toml, or null. */
export function workspaceVersion(cargoToml) {
  const block = /^\[workspace\.package\]\n((?:(?!\[).*\n?)*)/m.exec(lf(cargoToml));
  return block ? (/^version\s*=\s*"([^"]+)"/m.exec(block[1])?.[1] ?? null) : null;
}

/** `[workspace.package]`'s repository in the text of Cargo.toml, or null. */
export function workspaceRepository(cargoToml) {
  const block = /^\[workspace\.package\]\n((?:(?!\[).*\n?)*)/m.exec(lf(cargoToml));
  return block ? (/^repository\s*=\s*"([^"]+)"/m.exec(block[1])?.[1]?.replace(/\/+$/, '') ?? null) : null;
}

/** Each file's text with the version replaced; throws a Problem when a file has no place for it. */
export const withVersion = {
  cargoToml(text, version) {
    let done = 0;
    const out = lf(text).replace(/^(\[workspace\.package\]\n(?:(?!\[).*\n)*?version\s*=\s*")[^"]+(")/m, (_, a, b) => {
      done++;
      return `${a}${version}${b}`;
    });
    if (done !== 1) throw new Problem('Cargo.toml has no version in [workspace.package]');
    return out;
  },
  /** The workspace's own crates: the packages without a `source`, all named `yoink-...`. */
  cargoLock(text, version) {
    let done = 0;
    const out = lf(text).replace(/^(\[\[package\]\]\nname = "yoink-[^"]+"\nversion = ")[^"]+("\n(?!source = ))/gm, (_, a, b) => {
      done++;
      return `${a}${version}${b}`;
    });
    if (done === 0) throw new Problem('Cargo.lock has no yoink-* package');
    return out;
  },
  packageJson(text, version) {
    let done = 0;
    const out = lf(text).replace(/^(\s*"version":\s*")[^"]+(")/m, (_, a, b) => {
      done++;
      return `${a}${version}${b}`;
    });
    if (done !== 1) throw new Problem('apps/ui/package.json has no version');
    return out;
  },
  /** The lock file names the package twice: at the top and as `packages[""]`. */
  packageLock(text, version) {
    let done = 0;
    const out = lf(text).replace(/("name": "yoink-ui",\n\s*"version": ")[^"]+(")/g, (_, a, b) => {
      done++;
      return `${a}${version}${b}`;
    });
    if (done !== 2) throw new Problem(`apps/ui/package-lock.json names yoink-ui ${done} time(s), not 2`);
    return out;
  },
};

/** The content of latest.json (Tauri's static update manifest). */
export function manifest({ version, notes, date, signature, url }) {
  return {
    version,
    notes,
    pub_date: date,
    platforms: Object.fromEntries(PLATFORMS.map((p) => [p, { signature, url }])),
  };
}

// ---------------------------------------------------------------------------------------------
// Commands

function today() {
  const d = new Date();
  const p = (n) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

function repoFacts() {
  const cargoToml = read(FILES.cargoToml);
  const version = workspaceVersion(cargoToml);
  const repository = workspaceRepository(cargoToml);
  if (!version) throw new Problem('Cargo.toml has no version in [workspace.package]');
  if (!repository) throw new Problem('Cargo.toml has no repository in [workspace.package]');
  return { version, repository };
}

function commandCheck() {
  selfTest();
  const { version, repository } = repoFacts();
  const found = problems(read(FILES.changelog), { version, repository });
  const ui = JSON.parse(read(FILES.packageJson)).version;
  if (ui !== version) found.push(`apps/ui/package.json has version ${ui}, Cargo.toml has ${version}`);
  if (found.length > 0) {
    console.error(`changelog: CHANGELOG.md is not in order:\n  ${found.join('\n  ')}`);
    return 1;
  }
  const doc = parse(read(FILES.changelog));
  const pending = hasEntries(doc.sections[0].body) ? 'with changes waiting under Unreleased' : 'nothing under Unreleased';
  console.log(`changelog: OK (${doc.sections.length - 1} version(s), newest ${version}, ${pending})`);
  return 0;
}

function commandNotes(args) {
  const version = args[0];
  if (!version) throw new Problem('notes needs a version, or "unreleased"');
  const notes = notesFor(read(FILES.changelog), version);
  if (notes === null) throw new Problem(`CHANGELOG.md has no section for ${version}`);
  process.stdout.write(`${notes}\n`);
  return 0;
}

function option(args, name) {
  const i = args.indexOf(name);
  if (i < 0) return null;
  if (i + 1 >= args.length) throw new Problem(`${name} needs a value`);
  return args.splice(i, 2)[1];
}

function commandRelease(args) {
  const date = option(args, '--date') ?? today();
  const version = (args[0] ?? '').replace(/^v/, '');
  if (!version || args.length !== 1) throw new Problem('release needs one version, as in: release 0.2.0');
  const { version: current, repository } = repoFacts();
  if (VERSION.test(version) && compareVersions(version, current) <= 0) {
    throw new Problem(`${version} is not newer than ${current}, the version in Cargo.toml`);
  }
  // Everything is worked out first, so a problem with one file leaves all of them as they were.
  const texts = Object.fromEntries(Object.entries(FILES).map(([k, f]) => [k, read(f)]));
  const out = {
    changelog: released(texts.changelog, version, date, repository),
    cargoToml: withVersion.cargoToml(texts.cargoToml, version),
    cargoLock: withVersion.cargoLock(texts.cargoLock, version),
    packageJson: withVersion.packageJson(texts.packageJson, version),
    packageLock: withVersion.packageLock(texts.packageLock, version),
  };
  for (const [k, text] of Object.entries(out)) writeLike(FILES[k], texts[k], text);
  console.log(`changelog: ${current} -> ${version}, dated ${date}`);
  for (const k of Object.keys(out)) console.log(`  wrote ${path.relative(ROOT, FILES[k])}`);
  console.log('Next: read the new section of CHANGELOG.md, run the gate, commit, and build the');
  console.log('packages as AGENTS.md describes under "Changelog and releases".');
  return 0;
}

function commandManifest(args) {
  const installer = option(args, '--installer');
  const signatureFile = option(args, '--signature');
  const outDir = option(args, '--out');
  const date = option(args, '--date') ?? new Date().toISOString().replace(/\.\d+Z$/, 'Z');
  if (!installer || !signatureFile || !outDir || args.length > 0) {
    throw new Problem('manifest needs --installer <exe> --signature <sig> --out <dir>');
  }
  if (Number.isNaN(new Date(date).getTime())) throw new Problem(`--date ${date} is not a time`);
  const { version, repository } = repoFacts();
  const notes = notesFor(read(FILES.changelog), version);
  if (notes === null || !hasEntries(notes)) {
    throw new Problem(`CHANGELOG.md has no section for ${version}: write one (node scripts/changelog.mjs release ${version})`);
  }
  const updater = JSON.parse(read(FILES.tauriConf)).plugins?.updater;
  if (!updater?.pubkey) throw new Problem('tauri.conf.json has no plugins.updater.pubkey');
  const signature = read(signatureFile).trim();
  const checked = verify(updater.pubkey, signature, fs.readFileSync(installer));
  if (!checked.ok) {
    throw new Problem(`the update signature of ${path.basename(installer)} does not verify with the public key in ` +
      `tauri.conf.json: ${checked.reason}. No copy of Yoink would install this update.`);
  }
  if (checked.fields.version !== version) {
    throw new Problem(`the signature was made for version ${checked.fields.version ?? '(none)'}, not ${version}; ` +
      'sign with --app-version (the updater requires it)');
  }
  const url = `${repository}/releases/download/v${version}/${encodeURIComponent(path.basename(installer))}`;
  fs.mkdirSync(outDir, { recursive: true });
  const latest = path.join(outDir, 'latest.json');
  const releaseNotes = path.join(outDir, 'RELEASE-NOTES.md');
  fs.writeFileSync(latest, `${JSON.stringify(manifest({ version, notes, date, signature, url }), null, 2)}\n`);
  fs.writeFileSync(releaseNotes, `${notes}\n`);
  console.log(`changelog: signature verified (key ${checked.keyId}, version ${version})`);
  console.log(`  wrote ${latest}`);
  console.log(`  wrote ${releaseNotes}`);
  console.log(`  the update is offered from ${url}`);
  return 0;
}

// ---------------------------------------------------------------------------------------------
// This script's own tests, run by `check`.

function selfTest() {
  const assert = (ok, what) => {
    if (!ok) throw new Error(`changelog self-test failed: ${what}`);
  };
  const same = (a, b, what) => assert(JSON.stringify(a) === JSON.stringify(b), `${what}: got ${JSON.stringify(a)}, want ${JSON.stringify(b)}`);
  const throws = (f, part, what) => {
    try {
      f();
    } catch (e) {
      return assert(e instanceof Problem && e.message.includes(part), `${what}: wrong error "${e.message}"`);
    }
    assert(false, `${what}: no error`);
  };
  const repo = 'https://example.test/o/r';
  const text = [
    '# Changelog', '', 'Words about the file.', '',
    '## [Unreleased]', '', '### Added', '', '- A new thing that wraps', '  onto a second line.', '',
    '## [0.2.0] - 2026-12-20', '', '### Fixed', '', '- A fix.', '',
    '## [0.1.0] - 2026-12-18', '', 'The first release.', '',
    `[Unreleased]: ${repo}/compare/v0.2.0...HEAD`,
    `[0.2.0]: ${repo}/compare/v0.1.0...v0.2.0`,
    `[0.1.0]: ${repo}/releases/tag/v0.1.0`, '',
  ].join('\n');

  const doc = parse(text);
  same(doc.sections.map((s) => [s.name, s.date]), [['Unreleased', null], ['0.2.0', '2026-12-20'], ['0.1.0', '2026-12-18']], 'sections');
  same(notesFor(text, '0.2.0'), '### Fixed\n\n- A fix.', 'notes of a version');
  same(notesFor(text, 'v0.1.0'), 'The first release.', 'notes with a v');
  same(notesFor(text, 'unreleased'), '### Added\n\n- A new thing that wraps\n  onto a second line.', 'unreleased notes');
  same(notesFor(text, '9.9.9'), null, 'missing notes');
  same(notesFor(text.replace(/\n/g, '\r\n'), '0.2.0'), '### Fixed\n\n- A fix.', 'CRLF');
  same(problems(text, { version: '0.2.0', repository: repo }), [], 'a good changelog');
  same(compareVersions('0.10.0', '0.9.9'), 1, 'compare');
  assert(!hasEntries('### Added\n\n') && hasEntries('### Added\n- x'), 'hasEntries');

  const bad = (edit, part, opts = { version: '0.2.0', repository: repo }) => {
    const found = problems(edit(text), opts);
    assert(found.some((p) => p.includes(part)), `expected a problem with "${part}", got ${JSON.stringify(found)}`);
  };
  bad((t) => t.replace('# Changelog', '# Changes'), 'first line');
  bad((t) => t.replace('## [Unreleased]\n', '## [Soon]\n'), 'first section');
  bad((t) => t.replace('## [0.2.0] - 2026-12-20', '## [0.2.0]'), 'needs a date');
  bad((t) => t.replace('2026-12-20', '2026-02-30'), 'needs a date');
  bad((t) => t.replace('## [0.2.0] - 2026-12-20', '## [0.2] - 2026-12-20'), 'not a version');
  bad((t) => t.replace('## [0.1.0] - 2026-12-18', '## [0.3.0] - 2026-12-18'), 'must be older');
  bad((t) => t.replace('2026-12-18', '2026-12-25'), 'dated after');
  bad((t) => t.replace('- A fix.\n', ''), 'is empty');
  bad((t) => t, 'newest released section', { version: '0.3.0', repository: repo });
  bad((t) => t.replace(`[0.2.0]: ${repo}/compare/v0.1.0...v0.2.0\n`, ''), 'is missing');
  bad((t) => t.replace('compare/v0.2.0...HEAD', 'compare/v0.1.0...HEAD'), 'must be');
  bad((t) => `${t}[0.0.1]: ${repo}/x\n`, 'names no section');

  const next = released(text, '0.3.0', '2026-12-24', repo);
  same(problems(next, { version: '0.3.0', repository: repo }), [], 'the released changelog');
  same(notesFor(next, '0.3.0'), '### Added\n\n- A new thing that wraps\n  onto a second line.', 'the moved notes');
  same(notesFor(next, 'unreleased'), '', 'the emptied top section');
  same(notesFor(next, '0.2.0'), '### Fixed\n\n- A fix.', 'the older notes');
  assert(next.includes(`[Unreleased]: ${repo}/compare/v0.3.0...HEAD\n[0.3.0]: ${repo}/compare/v0.2.0...v0.3.0\n[0.2.0]:`), 'the link lines');
  assert(next.startsWith('# Changelog\n\nWords about the file.\n\n## [Unreleased]\n\n## [0.3.0] - 2026-12-24\n\n### Added\n'), 'the top of the file');
  throws(() => released(text, '0.2.0', '2026-12-24', repo), 'already has a section', 'release of an existing version');
  throws(() => released(text, '0.1.5', '2026-12-24', repo), 'is not newer', 'release of an older version');
  throws(() => released(text, '0.3', '2026-12-24', repo), 'not a version', 'release of a bad version');
  throws(() => released(text, '0.3.0', '2026-12-19', repo), 'is before', 'release dated before the last one');
  throws(() => released(text, '0.3.0', 'tomorrow', repo), 'not a date', 'release with a bad date');
  throws(() => released(next, '0.4.0', '2026-12-25', repo), 'nothing under', 'release of nothing');
  throws(() => released(text.replace('## [0.1.0] - 2026-12-18', '## [0.1.0]'), '0.3.0', '2026-12-24', repo), 'not in order', 'release from a broken file');
  // The first release of a project: no older version to compare with.
  const first = released(`# Changelog\n\n## [Unreleased]\n\n- Everything.\n`, '0.1.0', '2026-12-18', repo);
  same(problems(first, { version: '0.1.0', repository: repo }), [], 'the first release');

  const cargo = '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "0.1.0"\nedition = "2024"\nrepository = "https://example.test/o/r/"\n\n[workspace.dependencies]\nserde = { version = "1.0.230" }\n';
  same(workspaceVersion(cargo), '0.1.0', 'the workspace version');
  same(workspaceRepository(cargo), repo, 'the repository');
  same(workspaceVersion('[package]\nversion = "1.0.0"\n'), null, 'no workspace version');
  same(withVersion.cargoToml(cargo, '0.2.0'), cargo.replace('version = "0.1.0"\nedition', 'version = "0.2.0"\nedition'), 'Cargo.toml');
  throws(() => withVersion.cargoToml('[workspace.dependencies]\nx = { version = "1" }\n', '0.2.0'), 'no version', 'Cargo.toml without a version');
  const lock = '[[package]]\nname = "yoink-media"\nversion = "0.1.0"\n\n[[package]]\nname = "yoink-ui"\nversion = "0.1.0"\ndependencies = [\n "serde",\n]\n\n' +
    '[[package]]\nname = "serde"\nversion = "0.1.0"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n\n' +
    '[[package]]\nname = "yoink-elsewhere"\nversion = "0.1.0"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n';
  same(withVersion.cargoLock(lock, '0.2.0'),
    lock.replace('"yoink-media"\nversion = "0.1.0"', '"yoink-media"\nversion = "0.2.0"').replace('"yoink-ui"\nversion = "0.1.0"', '"yoink-ui"\nversion = "0.2.0"'),
    'Cargo.lock');
  const pkg = '{\n  "name": "yoink-ui",\n  "private": true,\n  "version": "0.1.0",\n  "dependencies": { "x": "0.1.0" }\n}\n';
  same(withVersion.packageJson(pkg, '0.2.0'), pkg.replace('"version": "0.1.0"', '"version": "0.2.0"'), 'package.json');
  const pkgLock = '{\n  "name": "yoink-ui",\n  "version": "0.1.0",\n  "packages": {\n    "": {\n      "name": "yoink-ui",\n      "version": "0.1.0"\n    },\n    "node_modules/x": {\n      "version": "0.1.0"\n    }\n  }\n}\n';
  same(withVersion.packageLock(pkgLock, '0.2.0'),
    pkgLock.replace('"name": "yoink-ui",\n  "version": "0.1.0"', '"name": "yoink-ui",\n  "version": "0.2.0"').replace('"name": "yoink-ui",\n      "version": "0.1.0"', '"name": "yoink-ui",\n      "version": "0.2.0"'),
    'package-lock.json');

  // Signatures: what the packaging step relies on to refuse an installer nobody could install.
  const key = generateTestKey();
  const data = Buffer.from('an installer');
  const signature = key.sign(data, { file: 'Yoink-setup.exe', version: '0.2.0', timestamp: 1 });
  const good = verify(key.publicKey, signature, data);
  assert(good.ok && good.fields.version === '0.2.0' && good.fields.file === 'Yoink-setup.exe' && good.keyId === key.keyId, 'a good signature');
  assert(!verify(key.publicKey, signature, Buffer.from('an installer!')).ok, 'a changed file');
  assert(!verify(generateTestKey().publicKey, signature, data).ok, 'another key');
  const forged = Buffer.from(Buffer.from(signature, 'base64').toString('utf8').replace('version:0.2.0', 'version:9.9.9'), 'utf8').toString('base64');
  assert(!verify(key.publicKey, forged, data).ok, 'a changed version in the trusted comment');
  assert(!verify(key.publicKey, 'bm9uc2Vuc2U=', data).ok && !verify('', signature, data).ok, 'nonsense');
  const made = manifest({ version: '0.2.0', notes: 'n', date: 'd', signature: 's', url: 'u' });
  same(Object.keys(made), ['version', 'notes', 'pub_date', 'platforms'], 'the manifest fields');
  same(made.platforms, { 'windows-x86_64-nsis': { signature: 's', url: 'u' }, 'windows-x86_64': { signature: 's', url: 'u' } }, 'the manifest platforms');
}

// ---------------------------------------------------------------------------------------------

function main() {
  const [command, ...args] = process.argv.slice(2);
  const commands = { check: commandCheck, notes: commandNotes, release: commandRelease, manifest: commandManifest };
  if (!command || !(command in commands)) {
    console.error('usage: node scripts/changelog.mjs check | notes <version> | release <version> [--date YYYY-MM-DD] |');
    console.error('       manifest --installer <exe> --signature <sig> --out <dir> [--date <RFC 3339>]');
    return 2;
  }
  try {
    return commands[command](args);
  } catch (e) {
    if (!(e instanceof Problem)) throw e;
    console.error(`changelog: ${e.message}`);
    return 1;
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exitCode = main();
}
