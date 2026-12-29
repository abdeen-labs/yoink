// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// Checks of settings-apply.ts (the settings page's send queue), run by `npm run check` with
// Node's type stripping. Timers are a hand-run fake clock; the recorder is a fake `send`.

import type { Settings, SettingsSetResult } from './api/types';
import {
  APPLY_DELAY_MS,
  changedPaths,
  delayFor,
  getPath,
  mergeAnswer,
  restartsBuffer,
  RESTART_DELAY_MS,
  SettingsQueue,
  setPath,
} from './settings-apply.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

function base(): Settings {
  return {
    version: 1,
    general: { start_with_windows: true, clips_dir: null, save_toast: true, save_sound: false, save_sound_kind: 'glint', check_for_updates: true },
    replay: { seconds: 30, only_new: false, hotkey: 'Alt+S', hotkey_mode: 'register', folder_hotkey: null },
    capture: { when: 'always', display: 'auto', cursor: true, mode: 'display' },
    video: {
      resolution: '1080p',
      fps: 60,
      bitrate_kbps: 20000,
      rate_control: 'vbr',
      encoder: 'auto',
      preset: 'balanced',
      hdr_tonemap: true,
    },
    audio: {
      bitrate_kbps: 160,
      mic: { enabled: true, device: null, gain_db: 0 },
      comms: { enabled: true, source: 'apps', device: null, apps: ['discord.exe'] },
      game: { enabled: true, source: 'all_other', device: null, exclude: [] },
    },
    games: { always: [], never: [] },
    performance: { gpu_priority: 'low' },
    export: { ffmpeg_path: null, dir: null, copy_to_clipboard: true, last_preset: '20mb', share_preset: '20mb' },
  };
}

// ---------------------------------------------------------------------------------------------
// Paths and the restart set

{
  const a = base();
  const b = base();
  b.video.fps = 120;
  b.games.always = ['cs2.exe'];
  b.general.save_sound = true;
  eq(changedPaths(a, b).sort(), ['games.always', 'general.save_sound', 'video.fps'], 'changed paths');
  eq(changedPaths(a, base()), [], 'no change');
  eq(getPath(b, 'video.fps'), 120, 'getPath');
  // Choosing an output changes the source and the device only: the app lists stay as they are.
  const out = base();
  out.audio.game.source = 'device';
  out.audio.comms.source = 'device';
  out.audio.comms.device = '{0.0.0.00000000}.{voice}';
  eq(changedPaths(base(), out).sort(), ['audio.comms.device', 'audio.comms.source', 'audio.game.source'], 'device mode: only source and device change');
  eq([out.audio.comms.apps, out.audio.game.exclude], [['discord.exe'], []], 'device mode: lists kept');
  setPath(a, 'audio.mic.gain_db', 3.5);
  eq(a.audio.mic.gain_db, 3.5, 'setPath');

  // Which changes restart the buffer (architecture 11.2).
  for (const p of ['replay.seconds', 'video.fps', 'video.bitrate_kbps', 'video.encoder', 'video.hdr_tonemap', 'capture.display', 'audio.bitrate_kbps']) {
    eq(restartsBuffer(p), true, `restarts: ${p}`);
  }
  for (const p of ['replay.only_new', 'replay.hotkey', 'replay.hotkey_mode', 'replay.folder_hotkey', 'capture.when', 'capture.cursor', 'audio.mic.gain_db', 'audio.comms.apps', 'audio.comms.source', 'audio.comms.device', 'audio.game.source', 'audio.game.device', 'audio.game.exclude', 'games.never', 'performance.gpu_priority', 'general.clips_dir', 'export.dir', 'videos']) {
    eq(restartsBuffer(p), false, `live: ${p}`);
  }
  eq(delayFor(['capture.cursor']), APPLY_DELAY_MS, '150 ms for a live change');
  eq(delayFor(['capture.cursor', 'video.fps']), RESTART_DELAY_MS, '600 ms when one restarts');
  eq([APPLY_DELAY_MS, RESTART_DELAY_MS], [150, 600], 'the two delays');

  // The answer replaces the copy except where kept.
  const answer = base();
  answer.games.always = ['cs2.exe'];
  const edited = base();
  edited.video.bitrate_kbps = 33000;
  edited.games.always = ['CS2.EXE'];
  const merged = mergeAnswer(answer, edited, ['video.bitrate_kbps']);
  eq([merged.video.bitrate_kbps, merged.games.always], [33000, ['cs2.exe']], 'merge keeps the edited field only');
}

// ---------------------------------------------------------------------------------------------
// The queue

class FakeClock {
  now = 0;
  private timers: { at: number; fn: () => void; id: number }[] = [];
  private next = 1;
  set = (fn: () => void, ms: number): unknown => {
    const id = this.next++;
    this.timers.push({ at: this.now + ms, fn, id });
    return id;
  };
  clear = (h: unknown): void => {
    this.timers = this.timers.filter((t) => t.id !== h);
  };
  advance(ms: number): void {
    const end = this.now + ms;
    for (;;) {
      this.timers.sort((a, b) => a.at - b.at);
      const t = this.timers[0];
      if (!t || t.at > end) break;
      this.timers.shift();
      this.now = t.at;
      t.fn();
    }
    this.now = end;
  }
  get pending(): number {
    return this.timers.length;
  }
}

interface Call {
  settings: Settings;
  at: number;
  resolve: (r: SettingsSetResult) => void;
  reject: (e: unknown) => void;
}

function harness() {
  const clock = new FakeClock();
  const calls: Call[] = [];
  const q = new SettingsQueue({
    send: (settings) =>
      new Promise((resolve, reject) => {
        calls.push({ settings, at: clock.now, resolve, reject });
      }),
    clock,
    changed: () => {},
  });
  q.load(base());
  return { clock, calls, q };
}

const tick = () => new Promise<void>((r) => setTimeout(r, 0));

async function run(): Promise<void> {
  // A live change is sent 150 ms after the last edit, as the whole object.
  {
    const { clock, calls, q } = harness();
    q.change((s) => (s.capture.cursor = false));
    clock.advance(100);
    q.change((s) => (s.general.save_sound = true));
    clock.advance(149);
    eq(calls.length, 0, 'not sent before 150 ms after the last edit');
    clock.advance(1);
    eq(calls.length, 1, 'sent at 150 ms');
    eq(calls[0]?.at, 250, 'sent 150 ms after the second edit');
    eq([calls[0]?.settings.capture.cursor, calls[0]?.settings.general.save_sound], [false, true], 'whole object with both edits');
  }

  // A change that restarts the buffer waits 600 ms; the status says so.
  {
    const { clock, calls, q } = harness();
    q.change((s) => (s.video.fps = 120));
    clock.advance(599);
    eq(calls.length, 0, 'restart change not sent at 599 ms');
    clock.advance(1);
    eq(calls.length, 1, 'restart change sent at 600 ms');
    const answer = structuredClone(calls[0]!.settings);
    calls[0]!.resolve({ settings: answer, restarted: true });
    await tick();
    eq(q.statusFor(['video.fps']), { text: 'Recording restarted', tone: 'ok', transient: true }, 'Recording restarted beside the control');
    eq(q.statusFor(['capture.cursor']), null, 'no status elsewhere');
    eq(q.recorder?.video.fps, 120, 'recorder copy replaced');
  }

  // One request at a time; edits made meanwhile are sent afterwards and the latest wins.
  {
    const { clock, calls, q } = harness();
    q.change((s) => (s.video.bitrate_kbps = 30000));
    clock.advance(600);
    eq(calls.length, 1, 'first request');
    q.change((s) => (s.video.bitrate_kbps = 31000));
    q.change((s) => (s.video.bitrate_kbps = 32000));
    clock.advance(600);
    eq(calls.length, 1, 'no second request while the first is on its way');
    calls[0]!.resolve({ settings: structuredClone(calls[0]!.settings), restarted: true });
    await tick();
    eq(calls.length, 2, 'second request after the answer');
    eq(calls[1]?.settings.video.bitrate_kbps, 32000, 'the latest edit wins');
    eq(q.edited?.video.bitrate_kbps, 32000, 'the answer did not undo the newer edit');
    calls[1]!.resolve({ settings: structuredClone(calls[1]!.settings), restarted: true });
    await tick();
    eq([calls.length, clock.pending, q.busy], [2, 0, false], 'idle afterwards');
  }

  // The answer does not overwrite a control that has focus.
  {
    const { clock, calls, q } = harness();
    q.beginEdit('replay.seconds');
    q.change((s) => (s.replay.seconds = 45));
    clock.advance(600);
    // The page goes on typing; the recorder answers with a sanitized value for both fields.
    const answer = structuredClone(calls[0]!.settings);
    answer.replay.seconds = 44;
    answer.games.always = ['x.exe'];
    calls[0]!.resolve({ settings: answer, restarted: true });
    await tick();
    eq(q.edited?.replay.seconds, 45, 'focused field keeps its text');
    eq(q.edited?.games.always, ['x.exe'], 'other fields take the answer');
    eq(q.recorder?.replay.seconds, 44, 'recorder copy is the answer');
    q.endEdit('replay.seconds');
  }

  // A refusal puts the control back and says why; a newer edit of another field stays.
  {
    const { clock, calls, q } = harness();
    q.change((s) => (s.video.fps = 120));
    clock.advance(600);
    q.change((s) => (s.capture.cursor = false));
    calls[0]!.reject({ code: 'internal', message: 'The settings file could not be written.' });
    await tick();
    eq(q.edited?.video.fps, 60, 'back to the recorder value');
    eq(q.statusFor(['video.fps']), { text: 'Not applied: The settings file could not be written', tone: 'err', transient: false }, 'Not applied status');
    eq(q.edited?.capture.cursor, false, 'a newer edit stays');
    clock.advance(150);
    eq(calls.length, 2, 'the newer edit is still sent');
    eq(calls[1]?.settings.video.fps, 60, 'without the refused value');
    calls[1]!.resolve({ settings: structuredClone(calls[1]!.settings), restarted: false });
    await tick();
    // Editing the field again clears its status.
    q.change((s) => (s.video.fps = 30));
    eq(q.statusFor(['video.fps']), null, 'status cleared by a new edit');
  }

  // A control of two paths (Save sound): an edit that changes one of them clears the status of
  // both.
  {
    const { clock, calls, q } = harness();
    const row = ['general.save_sound', 'general.save_sound_kind'];
    const bloop = (s: Settings) => {
      s.general.save_sound = true;
      s.general.save_sound_kind = 'bloop';
    };
    q.change(bloop, row);
    clock.advance(150);
    calls[0]!.reject({ code: 'internal', message: 'no' });
    await tick();
    eq(q.statusFor(row)?.tone, 'err', 'refused: a status on the row');
    // Glint is already the kind, so only the switch changes.
    eq(q.change((s) => (s.general.save_sound = true), row), ['general.save_sound'], 'one path changes');
    eq(q.statusFor(row), null, 'status of both paths cleared by a new edit');
  }

  // flush: sends at once and resolves with the outcome (the export panel's preferences).
  {
    const { calls, q } = harness();
    q.change((s) => (s.export.last_preset = '50mb'));
    const done = q.flush();
    eq(calls.length, 1, 'flush sends without waiting');
    calls[0]!.resolve({ settings: structuredClone(calls[0]!.settings), restarted: false });
    eq(await done, true, 'flush resolves true');
    q.change((s) => (s.export.dir = 'D:\\x'));
    const refused = q.flush();
    calls[1]!.reject({ code: 'internal', message: 'no' });
    eq(await refused, false, 'flush resolves false on a refusal');
    eq(q.edited?.export.dir, null, 'refused preference goes back');
  }

  // flush while a request is on its way: sent after it.
  {
    const { clock, calls, q } = harness();
    q.change((s) => (s.capture.cursor = false));
    clock.advance(150);
    q.change((s) => (s.export.last_preset = '1gb'));
    const done = q.flush();
    eq(calls.length, 1, 'waits for the request on its way');
    calls[0]!.resolve({ settings: structuredClone(calls[0]!.settings), restarted: false });
    await tick();
    eq(calls.length, 2, 'then sends');
    eq(calls[1]?.settings.export.last_preset, '1gb', 'with the flushed change');
    calls[1]!.resolve({ settings: structuredClone(calls[1]!.settings), restarted: false });
    eq(await done, true, 'resolves after its own request');
  }

  // dispose sends pending edits at once and leaves no timer.
  {
    const { clock, calls, q } = harness();
    q.change((s) => (s.video.fps = 30));
    eq(clock.pending, 1, 'a timer runs');
    q.dispose();
    eq([clock.pending, calls.length], [0, 1], 'dispose sends now and clears the timer');
  }

  // reset (the recorder went away) drops everything.
  {
    const { clock, q } = harness();
    q.change((s) => (s.video.fps = 30));
    q.reset();
    eq([q.edited, q.recorder, clock.pending, q.busy], [null, null, 0, false], 'reset');
  }

  console.log(`settings-apply: ${checks} checks passed`);
}

await run();
