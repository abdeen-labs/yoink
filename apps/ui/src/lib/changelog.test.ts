// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Checks of changelog.ts, run by `npm run check` with Node's type stripping.

import { notesFor, parseChangelog, parseInline, parseNotes } from './changelog.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

const t = (text: string) => ({ kind: 'text', text });
const b = (text: string) => ({ kind: 'bold', text });
const c = (text: string) => ({ kind: 'code', text });

const CHANGELOG = [
  '# Changelog',
  '',
  'What changed in each version. See [Keep a Changelog](https://keepachangelog.com/).',
  '',
  '## [Unreleased]',
  '',
  '### Added',
  '',
  '- **Updates from inside Yoink.** The window now checks once a day',
  '  whether a newer version exists.',
  '- **What\'s new.** Under `Settings, About`.',
  '',
  '## [0.2.0] - 2027-01-10',
  '',
  'A small release.',
  '',
  '### Fixed',
  '',
  '- A clip saved at midnight had the wrong day.',
  '',
  '## [0.1.0] - 2026-12-18',
  '',
  'The first release.',
  '',
  '[Unreleased]: https://github.com/abdeen-labs/yoink/compare/v0.2.0...HEAD',
  '[0.2.0]: https://github.com/abdeen-labs/yoink/compare/v0.1.0...v0.2.0',
  '[0.1.0]: https://github.com/abdeen-labs/yoink/releases/tag/v0.1.0',
  '',
].join('\n');

// ---------------------------------------------------------------------------------------------
// Sections

{
  const entries = parseChangelog(CHANGELOG);
  eq(
    entries.map((e) => [e.version, e.date]),
    [
      ['0.2.0', '2027-01-10'],
      ['0.1.0', '2026-12-18'],
    ],
    'versions without Unreleased',
  );
  eq(entries[1]?.body, 'The first release.', 'link reference lines and blank lines are dropped');
  eq(entries[0]?.body, 'A small release.\n\n### Fixed\n\n- A clip saved at midnight had the wrong day.', 'body');

  const all = parseChangelog(CHANGELOG, { unreleased: true });
  eq(all[0]?.version, 'Unreleased', 'Unreleased when asked for');
  eq(all[0]?.date, null, 'Unreleased has no date');
  eq(all.length, 3, 'three sections');
}

eq(notesFor(CHANGELOG, '0.1.0'), 'The first release.', 'notesFor a version');
eq(notesFor(CHANGELOG, 'v0.1.0'), 'The first release.', 'notesFor with a leading v');
eq(notesFor(CHANGELOG, 'unreleased').startsWith('### Added'), true, 'notesFor Unreleased');
eq(notesFor(CHANGELOG, '9.9.9'), '', 'notesFor an unknown version');
eq(notesFor(CHANGELOG.replace(/\n/g, '\r\n'), '0.1.0'), 'The first release.', 'CRLF line ends');
eq(parseChangelog('## 0.3.0 - 2027-02-01\n\nNo brackets.'), [{ version: '0.3.0', date: '2027-02-01', body: 'No brackets.' }], 'heading without brackets');
eq(parseChangelog('### [0.3.0]\n\nNot a section.'), [], 'a level-3 heading is not a section');

// ---------------------------------------------------------------------------------------------
// Inline runs

eq(parseInline('plain'), [t('plain')], 'plain');
eq(parseInline('a **bold** b'), [t('a '), b('bold'), t(' b')], 'bold');
eq(parseInline('run `yoinkd.exe quit` now'), [t('run '), c('yoinkd.exe quit'), t(' now')], 'code');
eq(parseInline('see [the docs](https://example.com) here'), [t('see the docs here')], 'link becomes its text');
eq(parseInline('**[Bold link](https://x)**'), [b('Bold link')], 'link inside bold');
eq(parseInline('`**not bold**`'), [c('**not bold**')], 'no bold inside code');
eq(parseInline('`[a](b)`'), [c('[a](b)')], 'no link inside code');
eq(parseInline('an [ref link][1]'), [t('an ref link')], 'reference link');
eq(parseInline('unclosed **bold'), [t('unclosed **bold')], 'unclosed bold stays text');
eq(parseInline('unclosed `code'), [t('unclosed `code')], 'unclosed code stays text');
eq(parseInline('<b>not html</b> & *em*'), [t('<b>not html</b> & *em*')], 'HTML and unknown syntax stay text');
eq(parseInline(''), [], 'empty line');

// ---------------------------------------------------------------------------------------------
// Blocks

eq(
  parseNotes(notesFor(CHANGELOG, 'Unreleased')),
  [
    { kind: 'heading', text: [t('Added')] },
    {
      kind: 'list',
      items: [
        [b('Updates from inside Yoink.'), t(' The window now checks once a day whether a newer version exists.')],
        [b("What's new."), t(' Under '), c('Settings, About'), t('.')],
      ],
    },
  ],
  'heading and a list with a continuation line',
);

eq(
  parseNotes('First line\nsecond line.\n\nAnother paragraph.'),
  [
    { kind: 'paragraph', text: [t('First line second line.')] },
    { kind: 'paragraph', text: [t('Another paragraph.')] },
  ],
  'paragraphs join their lines',
);

eq(
  parseNotes('- one\n\n- two\nAfter the list.'),
  [
    { kind: 'list', items: [[t('one')], [t('two')]] },
    { kind: 'paragraph', text: [t('After the list.')] },
  ],
  'a blank line between items keeps one list; an unindented line ends it',
);

eq(parseNotes('* star\n+ plus'), [{ kind: 'list', items: [[t('star')], [t('plus')]] }], 'other item markers');

// Malformed input: nothing throws, everything is kept as text.
eq(
  parseNotes('###\n-\n> quoted\n| a | b |\n<script>alert(1)</script>'),
  [{ kind: 'paragraph', text: [t('### - > quoted | a | b | <script>alert(1)</script>')] }],
  'malformed lines fall through as one paragraph of text',
);
eq(parseChangelog('just some text\nwithout sections'), [], 'no sections');
eq(
  parseChangelog('## [\n## ]'),
  [
    { version: '[', date: null, body: '' },
    { version: ']', date: null, body: '' },
  ],
  'broken headings are taken as written',
);

// Empty input.
eq(parseChangelog(''), [], 'empty changelog');
eq(notesFor('', '0.1.0'), '', 'notesFor on an empty changelog');
eq(parseNotes(''), [], 'empty notes');
eq(parseNotes('\n\n  \n'), [], 'blank notes');

console.log(`changelog: ${checks} checks passed`);
