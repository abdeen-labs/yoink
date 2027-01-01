// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// End-to-end smoke test of the real window (yoink.exe) with the real recorder (yoinkd.exe).
//
//   node scripts/smoke-window.mjs --dir <folder with yoink.exe and yoinkd.exe> [--port 9339] [--keep]
//
// Runs under the profile `smoke` with a new data folder in the temp directory (deleted at the
// end unless --keep). The page is driven through the WebView2 debugging port, which the window
// opens only in a non-default profile when YOINK_TEST_WEBVIEW_PORT is set. Node 22 or later,
// built-in modules only.
//
// Run A: the recorder runs before the window starts (every launch after the first): the
// frameless window and its top bar (no native title bar, the window controls, the drag regions,
// Maximize and Restore), status, typeface, settings (with the Game track recording an output
// device for a few seconds, then put back; the help lines of the game lists; the Save sound row,
// read without playing anything), subscriptions, an update (below), and
// a synthetic clip through the library, the editor (scrubbing in the timeline) and an export,
// then it and a copy selected with their checks and exported together from the selection bar,
// then a clip in Yoink's own form trimmed in the editor and saved as a new clip and in place, and
// cropped and saved in place;
// closed with WM_CLOSE. Run B: the window starts the recorder itself (the first launch), comes
// back at the size and place run A left, and is closed with the page's own Close button.
//
// The update (D-57): a server on 127.0.0.1 stands in for GitHub and offers a made-up version,
// signed with a key made for this run. Run A points the window at it with the test hook
// (YOINK_TEST_UPDATE_URL, YOINK_TEST_UPDATE_PUBKEY; honored in a non-default profile only): the
// daily check finds the version, the card shows its notes as text, a download that takes longer
// than a check may (23 s) passes the signature check, and a changed installer, one signed for
// another version and one announced as far too large are refused.
// Under the hook the window never runs an installer. Run B has no hook: the window must not
// check at all. Nothing here reaches the network, and no real signing key is involved.
//
// The script takes no screenshot, sends no keyboard or mouse input to the system (events are
// dispatched inside the page), plays no save sound, never uses the clipboard, never opens a
// system dialog, and only stops processes it started itself, by id.

import { spawn, spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import { appendFileSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { generateTestKey } from './lib/minisign.mjs';

// ---------------------------------------------------------------------------------------------
// Arguments

function usage(msg) {
  if (msg) console.error(`smoke: ${msg}`);
  console.error('usage: node scripts/smoke-window.mjs --dir <folder with yoink.exe and yoinkd.exe> [--port 9339] [--keep]');
  process.exit(2);
}

const opts = { dir: null, port: 9339, keep: false };
{
  const argv = process.argv.slice(2);
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--dir') opts.dir = argv[++i];
    else if (a === '--port') opts.port = Number(argv[++i]);
    else if (a === '--keep') opts.keep = true;
    else usage(`unknown argument ${a}`);
  }
}
if (!opts.dir) usage('--dir is required');
if (!Number.isInteger(opts.port) || opts.port < 1 || opts.port > 65535) usage('--port must be 1-65535');
if (Number(process.versions.node.split('.')[0]) < 22) usage('Node 22 or later is needed (built-in WebSocket)');

const DIR = path.resolve(opts.dir);
const UI_EXE = path.join(DIR, 'yoink.exe');
const DAEMON_EXE = path.join(DIR, 'yoinkd.exe');
for (const f of [UI_EXE, DAEMON_EXE]) if (!existsSync(f)) usage(`${f} does not exist`);

const PROFILE = 'smoke';
/** A hotkey no keyboard has, so the test recorder never competes with an installed copy. */
const SMOKE_HOTKEY = 'Ctrl+Alt+Shift+F24';
const CLIP_NAME = 'Desktop 2026-12-18 10-00-00.mp4';
/** A copy of the synthetic clip under another name, for exporting several clips at once. */
const CLIP2_NAME = 'Desktop 2026-12-18 10-01-00.mp4';
/** The synthetic clip's frame rate (makeClip). */
const CLIP_FPS = 30;
const EXPORT_LIMIT = 10_000_000;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const t0 = Date.now();

// ---------------------------------------------------------------------------------------------
// Reporting

const results = [];
function report(status, name, detail) {
  results.push({ status, name, detail });
  const tag = { ok: 'ok  ', fail: 'FAIL', skip: 'skip' }[status];
  let d = '';
  if (detail !== undefined && detail !== null && detail !== '') {
    d = typeof detail === 'string' ? detail : JSON.stringify(detail);
    if (d.length > 300) d = d.slice(0, 297) + '...';
    d = ': ' + d;
  }
  console.log(`${tag} ${name}${d}`);
}
const header = (text) => console.log(`\n== ${text}`);

// ---------------------------------------------------------------------------------------------
// Processes

/** `{ pid, exe }` of every yoink.exe and yoinkd.exe on the machine (by name, then path). */
function listYoinkProcesses() {
  const ps = spawnSync(
    'powershell.exe',
    [
      '-NoProfile',
      '-NonInteractive',
      '-Command',
      "Get-CimInstance Win32_Process -Filter \"Name='yoink.exe' OR Name='yoinkd.exe'\" | ForEach-Object { '{0}|{1}' -f $_.ProcessId, $_.ExecutablePath }",
    ],
    { encoding: 'utf8', windowsHide: true },
  );
  if (ps.status !== 0) throw new Error(`could not list processes: ${ps.stderr}`);
  return ps.stdout
    .split(/\r?\n/)
    .filter(Boolean)
    .map((l) => {
      const [pid, exe] = l.split('|');
      return { pid: Number(pid), exe: exe || '' };
    });
}
/**
 * The utility processes ("audio.mojom.AudioService", ...) started by the WebView2 browser process
 * of the window `pid`. They are grandchildren of yoink.exe.
 */
function webviewUtilities(pid) {
  const ps = spawnSync(
    'powershell.exe',
    [
      '-NoProfile',
      '-NonInteractive',
      '-Command',
      `$w = @(Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'"); $b = @($w | Where-Object { $_.ParentProcessId -eq ${pid} } | ForEach-Object { $_.ProcessId }); $w | Where-Object { $b -contains $_.ParentProcessId -and $_.CommandLine -match '--utility-sub-type=(\\S+)' } | ForEach-Object { $Matches[1] }`,
    ],
    { encoding: 'utf8', windowsHide: true },
  );
  if (ps.status !== 0) throw new Error(`could not list processes: ${ps.stderr}`);
  return ps.stdout.split(/\r?\n/).filter(Boolean);
}
const samePath = (a, b) => path.resolve(a).toLowerCase() === path.resolve(b).toLowerCase();
/** Processes started from `--dir`. */
const ours = () => listYoinkProcesses().filter((p) => p.exe && (samePath(p.exe, UI_EXE) || samePath(p.exe, DAEMON_EXE)));

/** Children this script started: pid -> { name, child, exit }. */
const started = new Map();
function start(exe, extraEnv, name) {
  const child = spawn(exe, [], { env: { ...baseEnv, ...extraEnv }, stdio: 'ignore', windowsHide: false });
  const rec = { name, child, exit: null };
  child.on('exit', (code, signal) => (rec.exit = { code, signal }));
  child.on('error', (e) => (rec.exit = { error: String(e.message || e) }));
  started.set(child.pid, rec);
  return rec;
}
const alive = (rec) => rec && rec.exit === null;

function isRunning(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

async function waitExit(pid, ms) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    if (!isRunning(pid)) return true;
    await sleep(200);
  }
  return !isRunning(pid);
}

/** Ends a process by id: TerminateProcess (Node's kill on Windows). */
function terminate(pid) {
  try {
    process.kill(pid);
  } catch {
    // already gone
  }
}

/** `yoinkd.exe quit --wait 15` for the test profile; resolves to its exit code. */
function quitRecorder() {
  return new Promise((resolve) => {
    const q = spawn(DAEMON_EXE, ['quit', '--wait', '15'], { env: baseEnv, stdio: ['ignore', 'pipe', 'pipe'] });
    let out = '';
    q.stdout.on('data', (d) => (out += d));
    q.stderr.on('data', (d) => (out += d));
    const timer = setTimeout(() => terminate(q.pid), 25_000);
    q.on('exit', (code) => {
      clearTimeout(timer);
      resolve({ code, out: out.trim() });
    });
    q.on('error', (e) => {
      clearTimeout(timer);
      resolve({ code: null, out: String(e.message || e) });
    });
  });
}

// ---------------------------------------------------------------------------------------------
// FFmpeg (the same places the app looks first: next to the programs, then PATH)

function findFfmpeg() {
  const candidates = [path.join(DIR, 'ffmpeg.exe')];
  for (const p of (process.env.PATH || '').split(';')) {
    const d = p.replace(/"/g, '').trim();
    if (d && path.isAbsolute(d)) candidates.push(path.join(d, 'ffmpeg.exe'));
  }
  return candidates.find((c) => existsSync(c)) ?? null;
}

/**
 * A 6 s clip the library accepts: testsrc2 video with noise at 24 Mbit/s (about 18 MB, so the
 * 10 MB export has to re-encode it) and three AAC tracks of quiet tones (-30 dBFS). Nothing of
 * the screen is ever written.
 */
function makeClip(ffmpeg, out) {
  mkdirSync(path.dirname(out), { recursive: true });
  const tone = (f) => `sine=frequency=${f}:sample_rate=48000,volume=-30dB`;
  const args = ['-hide_banner', '-loglevel', 'error', '-y', '-f', 'lavfi', '-i', `testsrc2=size=1280x720:rate=${CLIP_FPS},noise=alls=20:allf=t`];
  for (const f of [220, 440, 660]) args.push('-f', 'lavfi', '-i', tone(f));
  args.push('-map', '0:v', '-map', '1:a', '-map', '2:a', '-map', '3:a');
  args.push('-t', '6', '-c:v', 'libx264', '-preset', 'ultrafast', '-b:v', '24M', '-maxrate', '24M', '-bufsize', '24M');
  args.push('-g', '30', '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-b:a', '96k', '-ac', '2');
  args.push(out);
  const r = spawnSync(ffmpeg, args, { encoding: 'utf8', windowsHide: true, timeout: 60_000 });
  if (r.status !== 0) throw new Error(`ffmpeg failed: ${(r.stderr || r.error?.message || '').trim().slice(0, 200)}`);
  return statSync(out).size;
}

/**
 * A 6.4 s clip in the form the recorder writes, so its trim can be saved into the file: pictures in
 * order with a full one every second, no edit lists, three 48 kHz tracks, and Yoink's metadata.
 * 6.4 s is a whole number of AAC frames: FFmpeg would write a shorter last one, the recorder never.
 */
function makeYoinkClip(ffmpeg, out) {
  mkdirSync(path.dirname(out), { recursive: true });
  const args = ['-hide_banner', '-loglevel', 'error', '-y', '-f', 'lavfi', '-i', `testsrc2=size=640x360:rate=${CLIP_FPS}`];
  for (const f of [220, 440, 660]) args.push('-f', 'lavfi', '-i', `sine=frequency=${f}:sample_rate=48000,volume=-30dB`);
  args.push('-map', '0:v', '-map', '1:a', '-map', '2:a', '-map', '3:a', '-t', '6.4');
  args.push('-c:v', 'libx264', '-preset', 'ultrafast', '-bf', '0', '-g', String(CLIP_FPS), '-keyint_min', String(CLIP_FPS), '-sc_threshold', '0', '-pix_fmt', 'yuv420p');
  args.push('-c:a', 'aac', '-b:a', '96k', '-ac', '2', '-use_editlist', '0', '-video_track_timescale', String(CLIP_FPS * 1000), out);
  const r = spawnSync(ffmpeg, args, { encoding: 'utf8', windowsHide: true, timeout: 60_000 });
  if (r.status !== 0) throw new Error(`ffmpeg failed: ${(r.stderr || r.error?.message || '').trim().slice(0, 200)}`);
  const meta = Buffer.from(JSON.stringify({ app: 'Yoink', version: '0.0.0', clip_id: crypto.randomUUID(), created_utc: '2026-12-17T21:04:33Z', game: null }));
  const head = Buffer.alloc(24);
  head.writeUInt32BE(24 + meta.length, 0);
  head.write('uuid', 4, 'latin1');
  Buffer.from('8f2c5d0e6b7a4c119e59594f494e4b31', 'hex').copy(head, 8);
  appendFileSync(out, Buffer.concat([head, meta]));
}

// ---------------------------------------------------------------------------------------------
// The page, through the WebView2 debugging protocol

class Page {
  constructor(ws) {
    this.ws = ws;
    this.nextId = 1;
    this.pending = new Map();
    this.exceptions = [];
    this.consoleErrors = [];
    ws.onmessage = (m) => {
      const msg = JSON.parse(m.data);
      if (msg.id !== undefined) {
        const p = this.pending.get(msg.id);
        if (!p) return;
        this.pending.delete(msg.id);
        if (msg.error) p.rej(new Error(msg.error.message));
        else p.res(msg.result);
      } else if (msg.method === 'Runtime.exceptionThrown') {
        const d = msg.params.exceptionDetails;
        this.exceptions.push(d.exception?.description || d.text);
      } else if (msg.method === 'Runtime.consoleAPICalled' && msg.params.type === 'error') {
        this.consoleErrors.push(msg.params.args.map((a) => a.value ?? a.description ?? '').join(' '));
      }
    };
    ws.onclose = () => {
      for (const p of this.pending.values()) p.rej(new Error('the debugging connection closed'));
      this.pending.clear();
      this.closed = true;
    };
  }

  static async connect(port, windowRec, ms = 30_000) {
    const end = Date.now() + ms;
    let last = '';
    while (Date.now() < end && alive(windowRec)) {
      try {
        const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
        const target = list.find((t) => t.type === 'page' && /^https?:\/\/tauri\.localhost/.test(t.url));
        if (target) {
          const ws = new WebSocket(target.webSocketDebuggerUrl);
          await new Promise((res, rej) => {
            ws.onopen = res;
            ws.onerror = (e) => rej(new Error(`websocket: ${e.message || 'refused'}`));
          });
          const page = new Page(ws);
          await page.send('Runtime.enable');
          return { page, url: target.url };
        }
        last = `no page target yet (${list.length} targets)`;
      } catch (e) {
        last = String(e.message || e);
      }
      await sleep(250);
    }
    throw new Error(alive(windowRec) ? `debugging port not reached: ${last}` : `the window exited: ${JSON.stringify(windowRec.exit)}`);
  }

  send(method, params = {}) {
    if (this.closed) return Promise.reject(new Error('the debugging connection is closed'));
    const id = this.nextId++;
    return new Promise((res, rej) => {
      this.pending.set(id, { res, rej });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  /** Evaluates `expression` in the page (promises awaited) and returns its value. */
  async js(expression, timeoutMs = 20_000) {
    let timer;
    const timeout = new Promise((_, rej) => (timer = setTimeout(() => rej(new Error('evaluation timed out')), timeoutMs)));
    try {
      const r = await Promise.race([
        this.send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true }),
        timeout,
      ]);
      if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
      return r.result.value;
    } finally {
      clearTimeout(timer);
    }
  }

  /** Calls a Tauri command of the window. */
  invoke(cmd, args = {}) {
    return this.js(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args)})`);
  }

  /** Evaluates `expression` until it returns a truthy value; returns it, or throws `what`. */
  async until(expression, ms, what, windowRec) {
    const end = Date.now() + ms;
    let last;
    while (Date.now() < end) {
      if (windowRec && !alive(windowRec)) throw new Error(`the window exited: ${JSON.stringify(windowRec.exit)}`);
      last = await this.js(expression);
      if (last) return last;
      await sleep(250);
    }
    throw new Error(`${what} (timed out after ${Math.round(ms / 1000)} s)`);
  }

  close() {
    try {
      this.ws.close();
    } catch {
      // gone
    }
  }
}

// Helpers evaluated in the page.
const PAGE_HELPERS = `
  window.__smoke = {
    text: (el) => (el?.innerText ?? '').replace(/\\s+/g, ' ').trim(),
    button: (root, re) => [...(root ?? document).querySelectorAll('button')].find((b) => re.test(b.innerText.replace(/\\s+/g, ' ').trim()) || re.test(b.getAttribute('aria-label') ?? '')),
    wait: (ms) => new Promise((r) => setTimeout(r, ms)),
    // Whether a mouse press on el starts a window drag: the rule of Tauri's drag script
    // (tauri/src/window/scripts/drag.js) over the path a press on el would have.
    drags: (el) => {
      const clickable = (e) =>
        ['A', 'BUTTON', 'INPUT', 'SELECT', 'TEXTAREA', 'LABEL', 'SUMMARY'].includes(e.tagName) ||
        (e.hasAttribute('contenteditable') && e.getAttribute('contenteditable') !== 'false') ||
        (e.hasAttribute('tabindex') && e.getAttribute('tabindex') !== '-1') ||
        ['button', 'link', 'menuitem', 'tab', 'checkbox', 'radio', 'switch', 'option'].includes(e.getAttribute('role'));
      const path = [];
      for (let n = el; n; n = n.parentNode) path.push(n);
      for (const e of path) {
        if (!(e instanceof HTMLElement)) continue;
        const attr = e.getAttribute('data-tauri-drag-region');
        if (clickable(e) && attr === null) return false;
        if (attr === null) continue;
        if (attr === 'false') return false;
        if (attr === 'deep') return true;
        if (attr === '' || attr === 'true') return e === path[0];
      }
      return false;
    },
    controls: () => [...document.querySelectorAll('header.topbar .controls button')],
    // The editor's timeline: a pointer event (a DOM event, never system input) on el at the
    // fraction f of the time axis, mouse main button by default.
    pointer: (el, type, f, o = {}) => {
      const axis = document.querySelector('section.editor .well .row.ruler .axis').getBoundingClientRect();
      const r = el.getBoundingClientRect();
      const up = type === 'pointerup';
      const button = type === 'pointermove' ? -1 : (o.button ?? 0);
      const buttons = up ? 0 : (o.buttons ?? 1);
      el.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, composed: true, pointerId: o.id ?? 41, pointerType: o.type ?? 'mouse', isPrimary: true, button, buttons, clientX: axis.left + f * axis.width, clientY: r.top + r.height / 2 }));
    },
    // The time the transport shows (MM:SS.cc, in seconds) and the video element's.
    now: () => {
      const m = /^(\\d+):(\\d+(?:\\.\\d+)?)$/.exec(document.querySelector('section.editor .transport .now')?.innerText.trim() ?? '');
      const v = document.querySelector('section.editor video');
      return { shown: m ? Number(m[1]) * 60 + Number(m[2]) : null, video: v ? v.currentTime : null, duration: v ? v.duration : null };
    },
    // The page asks through @tauri-apps/api's Window.isMaximized, which is this command.
    isMaximized: () => window.__TAURI_INTERNALS__.invoke('plugin:window|is_maximized', { label: 'main' }),
  };
  true;
`;

/**
 * The test window's frame seen from outside (per-monitor DPI aware, physical pixels): how far
 * the client area starts below the window's top edge (a native title bar is 30 px or more), and
 * the border color if DWM tells it.
 */
function windowFrame(pid) {
  const script = `
    $ErrorActionPreference = 'Stop'
    Add-Type -Namespace Smoke -Name W -MemberDefinition @"
      [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
      [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
      [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
      [DllImport("user32.dll")] public static extern int GetWindowTextLength(IntPtr h);
      [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out uint v, int size);
      [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
      [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
"@
    [void][Smoke.W]::SetThreadDpiAwarenessContext([IntPtr]::new(-4))
    $h = (Get-Process -Id ${Number(pid)}).MainWindowHandle
    if ($h -eq [IntPtr]::Zero) { 'nohandle'; exit 0 }
    $r = New-Object Smoke.W+RECT
    [void][Smoke.W]::GetWindowRect($h, [ref]$r)
    $p = New-Object Smoke.W+POINT
    [void][Smoke.W]::ClientToScreen($h, [ref]$p)
    $v = [uint32]0
    $hr = [Smoke.W]::DwmGetWindowAttribute($h, 34, [ref]$v, 4)
    '{0}|{1}|{2}|{3}|{4}' -f $r.Top, $p.Y, $hr, $v, (Get-Process -Id ${Number(pid)}).MainWindowTitle
  `;
  const ps = spawnSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], { encoding: 'utf8', windowsHide: true, timeout: 60_000 });
  if (ps.status !== 0) throw new Error(`could not read the window frame: ${(ps.stderr || ps.error?.message || '').trim().slice(0, 200)}`);
  const out = ps.stdout.trim();
  if (out === 'nohandle') throw new Error('the process has no main window');
  const [top, clientTop, hr, color, title] = out.split('|');
  return { gap: Number(clientTop) - Number(top), border: Number(hr) === 0 ? Number(color) : null, title };
}

/** `<data>\local\ui-state.json` (the window's remembered geometry), or null. */
function readWindowState() {
  const f = path.join(dataDir, 'local', 'ui-state.json');
  if (!existsSync(f)) return null;
  return JSON.parse(readFileSync(f, 'utf8'));
}

// ---------------------------------------------------------------------------------------------
// A made-up update: a local server in place of GitHub, and a signing key made for this run

const UPDATE_VERSION = '99.0.0';
const UPDATE_FILE = `Yoink-${UPDATE_VERSION}-win-x64-setup.exe`;
/** Notes with markup in them: the window has to show it as text and run none of it. */
const UPDATE_NOTES = [
  '### Added',
  '',
  '- **A made-up update** for the smoke test.',
  '- <img src="x" onerror="window.__smokeMarkupRan = 1"> stays text.',
].join('\n');
const UPDATE_CARD = `document.querySelector('[role="group"][aria-labelledby^="update-card"]')`;
const UPDATE_PILL = `document.querySelector('header.topbar button[aria-label^="Update:"]')`;

/**
 * Serves `/latest.json` and the "installer" it names (random bytes: nothing ever runs them).
 * `mode` chooses what the next requests get:
 *   good            the version, signed for it
 *   tampered        the same manifest, but one byte of the installer is changed
 *   wrong-version   the manifest announces 99.1.0 with the installer signed for 99.0.0
 *   huge            the installer is announced as 600 MiB and never finishes
 *   older           the manifest announces 0.0.1
 *   down            every request fails with 503
 * `slowSeconds` spreads the installer over that many seconds, one piece a second.
 */
class UpdateServer {
  constructor() {
    this.mode = 'good';
    this.slowSeconds = 0;
    this.requests = [];
    this.key = generateTestKey();
    this.payload = crypto.randomBytes(3 * 1024 * 1024);
    this.signature = this.key.sign(this.payload, { file: UPDATE_FILE, version: UPDATE_VERSION });
    this.server = http.createServer((req, res) => this.answer(req, res));
  }

  async listen() {
    await new Promise((res, rej) => {
      this.server.once('error', rej);
      this.server.listen(0, '127.0.0.1', res);
    });
    this.port = this.server.address().port;
    this.url = `http://127.0.0.1:${this.port}/latest.json`;
  }

  count(pathname) {
    return this.requests.filter((r) => r === pathname).length;
  }

  answer(req, res) {
    const pathname = new URL(req.url, 'http://127.0.0.1').pathname;
    this.requests.push(pathname);
    const send = (status, type, body) => {
      res.writeHead(status, { 'content-type': type, 'content-length': body.length, 'cache-control': 'no-store' });
      res.end(body);
    };
    if (req.method !== 'GET' || this.mode === 'down') return send(503, 'text/plain', Buffer.from('down'));
    if (pathname === '/latest.json') {
      const version = this.mode === 'wrong-version' ? '99.1.0' : this.mode === 'older' ? '0.0.1' : UPDATE_VERSION;
      const manifest = {
        version,
        notes: UPDATE_NOTES,
        pub_date: '2026-12-18T10:00:00Z',
        platforms: { 'windows-x86_64': { signature: this.signature, url: `http://127.0.0.1:${this.port}/${UPDATE_FILE}` } },
      };
      return send(200, 'application/json', Buffer.from(JSON.stringify(manifest)));
    }
    if (pathname === `/${UPDATE_FILE}`) {
      const head = (length) => res.writeHead(200, { 'content-type': 'application/octet-stream', 'content-length': length, 'cache-control': 'no-store' });
      if (this.mode === 'huge') {
        // Never finished: the window has to hang up on it.
        head(600 * 1024 * 1024);
        res.write(this.payload.subarray(0, 65536));
        return undefined;
      }
      let body = this.payload;
      if (this.mode === 'tampered') {
        body = Buffer.from(body);
        body[body.length >> 1] ^= 0x01;
      }
      if (this.slowSeconds > 0) {
        const parts = this.slowSeconds;
        const size = Math.ceil(body.length / parts);
        let i = 0;
        head(body.length);
        const timer = setInterval(() => {
          res.write(body.subarray(i * size, Math.min(body.length, (i + 1) * size)));
          if (++i >= parts) {
            clearInterval(timer);
            res.end();
          }
        }, 1000);
        res.on('close', () => clearInterval(timer));
        return undefined;
      }
      return send(200, 'application/octet-stream', body);
    }
    return send(404, 'text/plain', Buffer.from('not found'));
  }

  close() {
    this.server.closeAllConnections?.();
    this.server.close();
  }
}

// ---------------------------------------------------------------------------------------------
// Steps

/** A test run against one window process; every step checks the window is still alive after it. */
class Run {
  constructor(windowRec) {
    this.win = windowRec;
    this.page = null;
    this.broken = false;
  }

  /** Runs `fn`; reports ok with its value, `skip` when it returns `{ skip }`, or FAIL. */
  async step(name, fn, { settle = 400, critical = false } = {}) {
    if (this.broken) return report('fail', name, 'not run: an earlier step left nothing to test') && undefined;
    if (!alive(this.win)) {
      this.broken = true;
      return report('fail', name, `not run: the window exited ${JSON.stringify(this.win.exit)}`);
    }
    let value;
    try {
      value = await fn();
    } catch (e) {
      await sleep(500);
      const msg = alive(this.win) ? String(e.message || e) : `the window exited ${JSON.stringify(this.win.exit)} (${e.message || e})`;
      report('fail', name, msg);
      if (critical || !alive(this.win)) this.broken = true;
      return undefined;
    }
    await sleep(settle);
    if (!alive(this.win)) {
      this.broken = true;
      report('fail', name, `the window exited after this step: ${JSON.stringify(this.win.exit)}`);
      return undefined;
    }
    if (value && typeof value === 'object' && 'skip' in value) report('skip', name, value.skip);
    else report('ok', name, value);
    return value ?? true;
  }

  async open(port) {
    await this.step(
      'window started and debugging port reached',
      async () => {
        const { page, url } = await Page.connect(port, this.win);
        this.page = page;
        return url;
      },
      { critical: true },
    );
    await this.step(
      'page loaded',
      async () => {
        await this.page.until(`document.readyState === 'complete' && !!document.querySelector('header.topbar')`, 20_000, 'the app did not mount', this.win);
        await this.page.js(PAGE_HELPERS);
        return 'header.topbar present';
      },
      { critical: true },
    );
  }

  async connected() {
    return this.step('window connected to the recorder (daemon_connection)', async () => {
      const c = await this.page.until(
        `window.__TAURI_INTERNALS__.invoke('daemon_connection').then((c) => (c.connected ? c : null))`,
        30_000,
        'not connected',
        this.win,
      );
      if (c.profile !== PROFILE) throw new Error(`connected to profile ${c.profile}, expected ${PROFILE}`);
      return c;
    });
  }

  /** Polls `update_status` until `pred` holds; returns that status. */
  async updateStatusUntil(pred, ms, what) {
    const end = Date.now() + ms;
    let s = null;
    while (Date.now() < end && alive(this.win)) {
      s = await this.page.invoke('update_status');
      if (pred(s)) return s;
      await sleep(200);
    }
    throw new Error(`${what}: ${JSON.stringify(s)}`);
  }

  /** Starts an install and returns the sentence it ends with (under the hook, never an install). */
  async updateInstallEnds() {
    await this.page.invoke('update_install');
    const s = await this.updateStatusUntil((x) => x.phase === 'idle' && x.error !== null, 60_000, 'the install did not end within 60 s');
    return s.error;
  }

  /** The update flow against the local server, with the test hook on (run A). */
  async update(server) {
    await this.step('update: the daily check ran on its own and found the made-up version', async () => {
      const s = await this.updateStatusUntil((x) => x.phase === 'idle' && (x.available !== null || x.error !== null), 40_000, 'no result within 40 s');
      if (s.error) throw new Error(`the check failed: ${s.error}`);
      if (s.channel !== 'installed') throw new Error(`channel ${s.channel}, expected installed (the test hook)`);
      if (s.available.version !== UPDATE_VERSION) throw new Error(`version ${s.available.version}`);
      if (s.available.published !== '2026-12-18T10:00:00Z') throw new Error(`published ${s.available.published}`);
      if (!/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/.test(s.checked_at ?? '')) throw new Error(`checked_at ${s.checked_at}`);
      if (server.count('/latest.json') !== 1) throw new Error(`the manifest was asked for ${server.count('/latest.json')} times`);
      if (server.requests.length !== 1) throw new Error(`requests: ${server.requests.join(', ')}`);
      return { current: s.current, available: s.available.version, checked_at: s.checked_at };
    });
    await this.step('update: update.json remembers the check and the version', async () => {
      const stored = JSON.parse(readFileSync(path.join(dataDir, 'local', 'update.json'), 'utf8'));
      if (stored.available?.version !== UPDATE_VERSION || !(stored.checked_unix > 1_700_000_000)) throw new Error(JSON.stringify(stored));
      return `checked_unix ${stored.checked_unix}`;
    });
    await this.step('update: the Update pill is in the top bar and does not drag the window', async () => {
      await this.page.until(`!!${UPDATE_PILL}`, 5000, 'no Update pill in the top bar');
      const r = await this.page.js(`({ label: ${UPDATE_PILL}.getAttribute('aria-label'), drags: __smoke.drags(${UPDATE_PILL}) })`);
      if (r.label !== `Update: Yoink ${UPDATE_VERSION} is available`) throw new Error(r.label);
      if (r.drags) throw new Error('a press on the pill would drag the window');
      return r.label;
    });
    await this.step('update: the card shows the version and the notes as text; markup in the notes is not run', async () => {
      await this.page.js(`${UPDATE_PILL}.click()`);
      const r = await this.page.until(
        `(() => {
          const c = ${UPDATE_CARD};
          if (!c) return null;
          return {
            heading: __smoke.text(c.querySelector('h2')),
            notes: __smoke.text(c.querySelector('section.notes')),
            elements: c.querySelectorAll('section.notes img, section.notes script, section.notes a, section.notes iframe').length,
            bold: [...c.querySelectorAll('section.notes strong')].map((e) => e.innerText),
            ran: window.__smokeMarkupRan ?? null,
            buttons: [...c.querySelectorAll('button')].map((b) => __smoke.text(b)),
          };
        })()`,
        5000,
        'the update card did not open',
      );
      if (r.heading !== `Yoink ${UPDATE_VERSION} available`) throw new Error(`heading ${r.heading}`);
      if (!r.notes.includes('A made-up update for the smoke test.')) throw new Error(`notes ${r.notes}`);
      if (!r.notes.includes('<img src="x" onerror=')) throw new Error(`the markup is not shown as text: ${r.notes}`);
      if (r.elements !== 0 || r.ran !== null) throw new Error(`markup from the notes became elements (${r.elements}) or ran (${r.ran})`);
      if (r.bold.join('|') !== 'A made-up update') throw new Error(`bold ${r.bold}`);
      if (r.buttons.join('|') !== 'Update now|Later') throw new Error(`buttons ${r.buttons}`);
      return r.heading;
    });
    await this.step('update: Update now downloads the installer over 23 s (longer than a check may take), with progress, and checks its signature; the test hook stops before running it', async () => {
      // A check is given 20 s. The download must not inherit that limit.
      server.slowSeconds = 23;
      const began = Date.now();
      try {
        await this.page.js(`__smoke.button(${UPDATE_CARD}, /^Update now$/).click()`);
        const progress = await this.page.until(
          `(() => {
            const c = ${UPDATE_CARD};
            const bar = c?.querySelector('[role="progressbar"]');
            const line = [...(c?.querySelectorAll('.footer p') ?? [])].map((p) => __smoke.text(p)).find((t) => /^Downloading… [\\d.]+ of 3 MB$/.test(t));
            const disabled = __smoke.button(c, /^Update now$/)?.disabled ?? null;
            return bar && line ? { line, now: Number(bar.getAttribute('aria-valuenow')), disabled } : null;
          })()`,
          15_000,
          'the card shows no download progress',
        );
        if (!(progress.now >= 0 && progress.now < 100)) throw new Error(`progress bar at ${progress.now}`);
        if (progress.disabled !== true) throw new Error('Update now is not disabled while downloading');
        const s = await this.updateStatusUntil((x) => x.phase === 'idle' && x.error !== null, 60_000, 'the install did not end within 60 s');
        const seconds = (Date.now() - began) / 1000;
        if (s.error !== 'Verified. A test profile does not run the installer.') throw new Error(s.error);
        if (seconds < 21) throw new Error(`the download ended after ${seconds.toFixed(1)} s, before the server had sent it`);
        if (server.count(`/${UPDATE_FILE}`) !== 1) throw new Error(`the installer was asked for ${server.count(`/${UPDATE_FILE}`)} times`);
        const shown = await this.page.until(`__smoke.text(${UPDATE_CARD}?.querySelector('.problem'))`, 3000, 'the card does not show the outcome');
        if (shown !== s.error) throw new Error(`the card says ${shown}`);
        return `"${progress.line}", then ${server.payload.length} bytes verified after ${seconds.toFixed(0)} s, not run`;
      } finally {
        server.slowSeconds = 0;
      }
    });
    await this.step('update: no installer was written to the temporary folder', async () => {
      const left = readdirSync(os.tmpdir()).filter((n) => n.includes(`-${UPDATE_VERSION}-updater-`));
      if (left.length) throw new Error(left.join(', '));
      return 'none';
    });
    await this.step('update: an installer changed in one byte is refused by the signature check', async () => {
      server.mode = 'tampered';
      const c = await this.page.invoke('update_check');
      if (c.error || c.available?.version !== UPDATE_VERSION) throw new Error(JSON.stringify(c));
      const error = await this.updateInstallEnds();
      if (!/failed signature verification/.test(error)) throw new Error(error);
      return error;
    });
    await this.step('update: a download announced as far larger than an update is stopped', async () => {
      server.mode = 'huge';
      const c = await this.page.invoke('update_check');
      if (c.error || c.available?.version !== UPDATE_VERSION) throw new Error(JSON.stringify(c));
      const error = await this.updateInstallEnds();
      if (error !== 'Update download exceeded the maximum allowed size and was canceled.') throw new Error(error);
      return error;
    });
    await this.step('update: an installer signed for another version than the one announced is refused', async () => {
      server.mode = 'wrong-version';
      const c = await this.page.invoke('update_check');
      if (c.error || c.available?.version !== '99.1.0') throw new Error(JSON.stringify(c));
      const error = await this.updateInstallEnds();
      if (!/failed signature verification/.test(error)) throw new Error(error);
      return error;
    });
    await this.step('update: a failing server is said in a sentence, and what was known is kept', async () => {
      server.mode = 'down';
      // The updater plugin writes one ERROR line for an endpoint that fails.
      expectedUpdaterErrors += 1;
      const c = await this.page.invoke('update_check');
      if (!c.error || c.phase !== 'idle') throw new Error(JSON.stringify(c));
      if (c.available?.version !== '99.1.0') throw new Error(`the known update was dropped: ${JSON.stringify(c.available)}`);
      return c.error;
    });
    await this.step('update: an older version on the server is no update, and the pill goes away', async () => {
      server.mode = 'older';
      const c = await this.page.invoke('update_check');
      if (c.error || c.available !== null) throw new Error(JSON.stringify(c));
      await this.page.until(`!${UPDATE_PILL}`, 5000, 'the pill is still in the top bar');
      const stored = JSON.parse(readFileSync(path.join(dataDir, 'local', 'update.json'), 'utf8'));
      if (stored.available !== null) throw new Error(`update.json still has ${JSON.stringify(stored.available)}`);
      return 'up to date';
    });
    await this.step('update: the version is found again and stays in update.json for run B', async () => {
      server.mode = 'good';
      const c = await this.page.invoke('update_check');
      if (c.error || c.available?.version !== UPDATE_VERSION) throw new Error(JSON.stringify(c));
      await this.page.until(`!!${UPDATE_PILL}`, 5000, 'the pill did not come back');
      return c.available.version;
    });
  }

  /** Settings, General and About: the switch, the state line and What's new (run A). */
  async updateSettings() {
    await this.step('General: Check for updates is a switch that is on', async () => {
      await this.settingsSection('general');
      const r = await this.page.js(`(() => {
        const row = [...document.querySelectorAll('main *')].find((e) => e.children.length === 0 && e.innerText?.trim() === 'Check for updates');
        const scope = row?.closest('[class*="row"]') ?? row?.parentElement?.parentElement;
        const sw = scope?.querySelector('[role="switch"], input[type="checkbox"]');
        return { found: !!row, on: sw ? (sw.getAttribute('aria-checked') ?? String(sw.checked)) : null };
      })()`);
      if (!r.found) throw new Error('no "Check for updates" row');
      if (r.on !== 'true') throw new Error(`the switch reads ${r.on}`);
      const got = await this.page.invoke('daemon_request', { method: 'settings.get', params: {} });
      const stored = (got?.settings ?? got)?.general?.check_for_updates;
      if (stored !== true) throw new Error(`the recorder has general.check_for_updates ${stored}`);
      return 'on, and the recorder stores it';
    });
    await this.step("About: the version's state line, Check now, Update… and What's new from the built-in changelog", async () => {
      await this.settingsSection('about');
      const info = await this.page.invoke('app_info');
      const r = await this.page.js(`(async () => {
        const main = document.querySelector('main');
        const show = __smoke.button(main, /^Show what's new$/);
        if (!show) return { error: "no What's new button" };
        show.scrollIntoView({ block: 'center' });
        show.click();
        await __smoke.wait(300);
        // What's new opens as a card over the window, and Close takes it away again.
        const card = document.querySelector('dialog[open]');
        const notes = card?.querySelector('.whats-new');
        const got = {
          state: __smoke.text(main.querySelector('.state')),
          check: !!__smoke.button(main, /^Check now$/),
          update: !!__smoke.button(main, /^Update…$/),
          card: !!card,
          title: __smoke.text(card?.querySelector('h2')),
          notes: __smoke.text(notes),
          items: notes ? notes.querySelectorAll('li').length : 0,
        };
        __smoke.button(card, /^Close$/)?.click();
        await __smoke.wait(300);
        return { ...got, closed: !document.querySelector('dialog[open]') };
      })()`);
      if (r.error) throw new Error(r.error);
      if (r.state !== `${UPDATE_VERSION} is available`) throw new Error(`state line: ${r.state}`);
      if (!r.check || !r.update) throw new Error(`Check now ${r.check}, Update… ${r.update}`);
      if (!r.card) throw new Error("Show what's new opened no card");
      if (r.title !== `What's new in ${info.version}`) throw new Error(`the card's title: ${r.title}`);
      if (!r.closed) throw new Error("the What's new card did not close");
      // The notes of the running version come from CHANGELOG.md, built into the page.
      const changelog = path.join(path.dirname(path.dirname(fileURLToPath(import.meta.url))), 'CHANGELOG.md');
      const has = existsSync(changelog) && new RegExp(`^## \\[${info.version.replace(/\./g, '\\.')}\\]`, 'm').test(readFileSync(changelog, 'utf8'));
      if (has && r.items === 0) throw new Error(`no notes for ${info.version}: ${r.notes}`);
      return { state: r.state, version: info.version, entries: r.items };
    });
  }

  /** Without the test hook a test profile never checks (run B). */
  async updateOff(server) {
    await this.step('update: without the test hook this profile never checks (channel off, no pill, no request)', async () => {
      const before = server.requests.length;
      // Past the 5 s after which a copy that checks would have asked.
      await sleep(7000);
      const s = await this.page.invoke('update_status');
      if (s.channel !== 'off' || s.available !== null || s.checked_at !== null) throw new Error(JSON.stringify(s));
      const codes = await this.page.js(`Promise.all(['update_check', 'update_install'].map((c) => window.__TAURI_INTERNALS__.invoke(c).then(() => 'resolved', (e) => e?.code ?? String(e))))`);
      if (codes.join('|') !== 'update_off|update_off') throw new Error(`update_check and update_install: ${codes.join(', ')}`);
      if (await this.page.js(`!!${UPDATE_PILL}`)) throw new Error('the Update pill shows');
      if (server.requests.length !== before) throw new Error(`the server was asked: ${server.requests.slice(before).join(', ')}`);
      return 'update_off';
    });
  }

  async appInfo() {
    return this.step('app_info says profile smoke', async () => {
      const info = await this.page.invoke('app_info');
      if (info.profile !== PROFILE) throw new Error(`profile ${info.profile}`);
      return info;
    });
  }

  async font() {
    return this.step('typeface Allo loaded in the real window', async () => {
      const r = await this.page.js(`(async () => {
        await document.fonts.ready;
        const faces = [...document.fonts].filter((f) => f.family.replace(/["']/g, '') === 'Allo');
        return { check: document.fonts.check('16px Allo'), faces: faces.map((f) => f.weight + ':' + f.status) };
      })()`);
      if (!r.check) throw new Error(`document.fonts.check('16px Allo') is false: ${JSON.stringify(r)}`);
      if (!r.faces.some((f) => f.endsWith(':loaded'))) throw new Error(`no Allo face is loaded: ${JSON.stringify(r.faces)}`);
      return r;
    });
  }

  async statusPopover() {
    await this.step('recorder status shows a state', () =>
      this.page.until(
        `(() => { const b = document.querySelector('header .status button.pill'); const w = b?.querySelector('.word')?.innerText.trim(); return w ? { state: w, details: b.querySelector('.details')?.innerText.trim() ?? null } : null; })()`,
        15_000,
        'no state word in the status pill',
        this.win,
      ),
    );
    await this.step('status popover opens (stats and meters for 1.5 s)', async () => {
      await this.page.js(`document.querySelector('header .status button.pill').click()`);
      const text = await this.page.until(
        `(() => { const p = document.querySelector('header .status [role="dialog"]') ?? document.querySelector('.popover[role="dialog"]'); return p && p.matches(':popover-open') ? __smoke.text(p).slice(0, 120) : null; })()`,
        5_000,
        'the popover did not open',
        this.win,
      );
      await sleep(1500);
      return text;
    });
    await this.step('status popover closes', async () => {
      await this.page.js(`document.querySelector('header .status button.pill').click()`);
      await this.page.until(
        `document.querySelector('header .status button.pill').getAttribute('aria-expanded') === 'false' && ![...document.querySelectorAll('.popover[role="dialog"]')].some((p) => p.matches(':popover-open'))`,
        5_000,
        'the popover is still open',
        this.win,
      );
      return 'closed';
    });
  }

  async tab(label) {
    return this.step(`go to ${label} with the tab button`, async () => {
      const ok = await this.page.js(`(() => { const b = [...document.querySelectorAll('nav.tabs button')].find((x) => x.innerText.trim() === ${JSON.stringify(label)}); if (!b) return false; b.click(); return true; })()`);
      if (!ok) throw new Error(`no tab button ${label}`);
      return this.page.until(
        `(() => { const b = [...document.querySelectorAll('nav.tabs button')].find((x) => x.innerText.trim() === ${JSON.stringify(label)}); return b?.getAttribute('aria-current') === 'page' ? 'current' : null; })()`,
        5_000,
        'the tab did not become current',
        this.win,
      );
    });
  }

  async settingsScroll() {
    return this.step('show every Settings section from the index, one at a time (about 1 s each)', async () => {
      const ids = await this.page.until(
        `(() => { const h = [...document.querySelectorAll('section.settings h2[id^="settings-"]')]; return h.length ? h.map((x) => x.id) : null; })()`,
        5_000,
        'no section headings',
        this.win,
      );
      const seen = [];
      for (const id of ids) {
        if (!alive(this.win)) throw new Error(`the window exited at ${id}`);
        const section = id.replace(/-title$/, '');
        const clicked = await this.page.js(`(() => { const a = document.querySelector('section.settings nav.index a[href="#${section}"]'); a?.click(); return !!a; })()`);
        if (!clicked) throw new Error(`no index entry for ${section}`);
        await sleep(1000);
        const now = await this.page.js(`(() => ({
          shown: [...document.querySelectorAll('section.settings [data-section]')].filter((s) => s.offsetParent !== null).map((s) => s.id),
          current: document.querySelector('section.settings nav.index a[aria-current]')?.getAttribute('href'),
          title: document.getElementById(${JSON.stringify(id)}).innerText.trim(),
        }))()`);
        if (now.shown.join() !== section || now.current !== '#' + section) throw new Error(`after a click on ${section}: ${JSON.stringify(now)}`);
        seen.push(now.title);
      }
      return seen;
    });
  }

  /** Shows one section of Settings, as a click on its index entry does. */
  async settingsSection(id) {
    const at = await this.page.js(`(async () => { document.querySelector('section.settings nav.index a[href="#settings-${id}"]')?.click(); await __smoke.wait(100); return document.getElementById('settings-${id}')?.offsetParent !== null; })()`);
    if (!at) throw new Error(`Settings does not show ${id}`);
  }

  /** Settings, Video: a Quality tile sets the size, the frame rate and the bitrate at once. */
  async quality() {
    return this.step('Video: the Quality tile Small sets 720p, 30 fps and 5 Mbps in the recorder, and the old choice comes back', async () => {
      await this.settingsSection('video');
      const get = async () => {
        const s = await this.page.invoke('daemon_request', { method: 'settings.get', params: {} });
        const v = (s?.settings ?? s).video;
        return `${v.resolution} ${v.fps} ${v.bitrate_kbps}`;
      };
      const tiles = `[...document.querySelectorAll('#settings-video [role="radiogroup"][aria-label="Quality"] [role="radio"]')]`;
      const chosen = () => this.page.js(`${tiles}.findIndex((t) => t.getAttribute('aria-checked') === 'true')`);
      const until = async (want) => {
        const end = Date.now() + 8_000;
        let got = '';
        while (Date.now() < end) {
          got = await get();
          if (got === want) return;
          await sleep(200);
        }
        throw new Error(`the recorder has ${got}, expected ${want}`);
      };
      const before = await get();
      const old = await chosen();
      if (old < 1) throw new Error(`tile ${old} is on for ${before}`);
      await this.page.js(`${tiles}[0].click()`);
      await until('720p 30 5000');
      if ((await chosen()) !== 0) throw new Error('Small is not on');
      await this.page.js(`${tiles}[${old}].click()`);
      await until(before);
      return { before, small: '720p 30 5000' };
    });
  }

  async hotkeyMatches() {
    return this.step('hotkey shown equals the recorder settings.get value', async () => {
      const s = await this.page.invoke('daemon_request', { method: 'settings.get', params: {} });
      const settings = s?.settings ?? s;
      const want = settings?.replay?.hotkey;
      if (!want) throw new Error(`settings.get has no replay.hotkey: ${JSON.stringify(s).slice(0, 200)}`);
      const shown = await this.page.js(`[...document.querySelectorAll('section.settings kbd.keys')].map((k) => k.getAttribute('aria-label'))`);
      if (!shown.includes(want)) throw new Error(`recorder says ${want}, page shows ${JSON.stringify(shown)}`);
      return { recorder: want, shown: want };
    });
  }

  /** Settings, Games: each game list has its own help line (ui-spec 8.1). */
  async gameListHelp() {
    return this.step('Games: Always a game and Never a game each have their help line', async () => {
      await this.settingsSection('games');
      const help = await this.page.js(`(() => {
        const rows = [...document.querySelectorAll('#settings-games .row')];
        const help = (label) => { const r = rows.find((x) => x.querySelector('.name')?.innerText.trim() === label); return r ? (r.querySelector('.help')?.innerText.trim() ?? '') : null; };
        return { always: help('Always a game'), never: help('Never a game') };
      })()`);
      const want = { always: 'Apps to always treat as games.', never: 'Apps to ignore during game detection.' };
      if (JSON.stringify(help) !== JSON.stringify(want)) throw new Error(`help lines ${JSON.stringify(help)}, expected ${JSON.stringify(want)}`);
      return help;
    });
  }

  /**
   * Settings, Recording: the Save sound row (D-54). Nothing is clicked and no sound is played: the
   * row is read, and the recorder is asked for a sound that does not exist.
   */
  async saveSound() {
    await this.step('Recording: Save sound offers Off, Glint, Bloop and Marimba; Off is chosen and the play button is off', async () => {
      await this.settingsSection('recording');
      const row = await this.page.js(`(() => {
        const g = document.querySelector('#settings-recording [role="radiogroup"][aria-label="Save sound"]');
        if (!g) return null;
        const play = g.closest('.line')?.querySelector('button.btn');
        return {
          segments: [...g.querySelectorAll('[role="radio"]')].map((b) => b.innerText.trim()),
          chosen: [...g.querySelectorAll('[role="radio"][aria-checked="true"]')].map((b) => b.innerText.trim()),
          play: play ? { label: play.getAttribute('aria-label'), disabled: play.disabled } : null,
        };
      })()`);
      const want = { segments: ['Off', 'Glint', 'Bloop', 'Marimba'], chosen: ['Off'], play: { label: 'Play save sound', disabled: true } };
      if (JSON.stringify(row) !== JSON.stringify(want)) throw new Error(`the row is ${JSON.stringify(row)}, expected ${JSON.stringify(want)}`);
      return row.segments.join(', ');
    });
    await this.step('the recorder has sound.preview: a sound it does not know is refused as bad_request', async () => {
      const r = await this.page.js(
        `window.__TAURI_INTERNALS__.invoke('daemon_request', { method: 'sound.preview', params: { kind: 'gong' } }).then(() => ({ played: true }), (e) => ({ code: e?.code ?? null, message: String(e?.message ?? e) }))`,
      );
      if (r?.code !== 'bad_request') throw new Error(`expected bad_request, got ${JSON.stringify(r)}`);
      return r.code;
    });
  }

  /**
   * Editor, timeline (ui-spec 6.2): a main-button press anywhere in the time area moves the
   * playhead to the time under the pointer and a drag follows the pointer; a press on a lane
   * header does not. The events are dispatched in the page. `fps` is the clip's frame rate: the
   * time may be off by up to two frames (the preview shows whole frames).
   */
  async timelineScrub(fps) {
    const tol = 2 / fps + 0.005;
    const lane = (sel) => `document.querySelector('section.editor .well ${sel} .axis')`;
    // Waits until the transport and the video both show `want` (seconds, ± tol).
    const at = (want, what) =>
      this.page.until(
        `(() => { const n = __smoke.now(); const ok = (t) => t !== null && Math.abs(t - ${want}) <= ${tol}; return ok(n.shown) && ok(n.video) ? n : null; })()`,
        5_000,
        `${what}: the transport and the video do not show ${want.toFixed(3)} s`,
        this.win,
      );
    const fmt = (n) => ({ shown: n.shown, video: Math.round(n.video * 1000) / 1000 });
    let duration = null;
    await this.step('timeline: a press in the middle of the video lane seeks to half the clip', async () => {
      duration = await this.page.js(`__smoke.now().duration`);
      if (!(duration > 0)) throw new Error(`no clip duration (${duration})`);
      await this.page.js(`(() => { const el = ${lane('.row.video')}; __smoke.pointer(el, 'pointerdown', 0.5); __smoke.pointer(el, 'pointerup', 0.5); })()`);
      const n = await at(duration / 2, 'video lane');
      return { duration, want: duration / 2, ...fmt(n) };
    });
    if (!duration) return;
    await this.step('timeline: a press at a quarter of the second audio lane seeks to a quarter of the clip', async () => {
      await this.page.js(`(() => { const el = document.querySelectorAll('section.editor .well .row.audio .axis')[1]; __smoke.pointer(el, 'pointerdown', 0.25); __smoke.pointer(el, 'pointerup', 0.25); })()`);
      return { want: duration / 4, ...fmt(await at(duration / 4, 'audio lane')) };
    });
    await this.step('timeline: press, move and release across a lane: the time follows, then stays', async () => {
      const el = `document.querySelectorAll('section.editor .well .row.audio .axis')[0]`;
      const seen = [];
      await this.page.js(`__smoke.pointer(${el}, 'pointerdown', 0.2)`);
      seen.push(fmt(await at(duration * 0.2, 'press at 0.2')));
      await this.page.js(`__smoke.pointer(${el}, 'pointermove', 0.6)`);
      seen.push(fmt(await at(duration * 0.6, 'moved to 0.6')));
      await this.page.js(`__smoke.pointer(${el}, 'pointermove', 0.8)`);
      seen.push(fmt(await at(duration * 0.8, 'moved to 0.8')));
      await this.page.js(`__smoke.pointer(${el}, 'pointerup', 0.8)`);
      // After the release a move changes nothing.
      await this.page.js(`__smoke.pointer(${el}, 'pointermove', 0.1, { buttons: 0 })`);
      await sleep(300);
      seen.push(fmt(await at(duration * 0.8, 'after the release')));
      return { want: [0.2, 0.6, 0.8, 0.8].map((f) => Math.round(f * duration * 1000) / 1000), seen };
    });
    await this.step('timeline: after a press whose release was missed, the next press of that pointer still seeks', async () => {
      const el = `document.querySelectorAll('section.editor .well .row.audio .axis')[2]`;
      // A press and no release: the scrub stays open.
      await this.page.js(`__smoke.pointer(${el}, 'pointerdown', 0.3, { id: 42 })`);
      const first = fmt(await at(duration * 0.3, 'the press without a release'));
      // A press from another pointer meanwhile is ignored (a second finger).
      await this.page.js(`__smoke.pointer(${el}, 'pointerdown', 0.1, { id: 43, type: 'touch' })`);
      await sleep(300);
      const other = fmt(await at(duration * 0.3, 'a press of another pointer'));
      await this.page.js(`__smoke.pointer(${el}, 'pointerup', 0.1, { id: 43, type: 'touch' })`);
      // The same pointer presses again elsewhere and lets go.
      await this.page.js(`(() => { const e = ${el}; __smoke.pointer(e, 'pointerdown', 0.7, { id: 42 }); __smoke.pointer(e, 'pointerup', 0.7, { id: 42 }); })()`);
      const second = fmt(await at(duration * 0.7, 'the second press'));
      // Then the scrub is over: a move changes nothing; a new press at 0.8 for the next step.
      await this.page.js(`__smoke.pointer(${el}, 'pointermove', 0.2, { id: 42, buttons: 0 })`);
      await sleep(300);
      await at(duration * 0.7, 'a move after the release');
      await this.page.js(`(() => { const e = ${el}; __smoke.pointer(e, 'pointerdown', 0.8); __smoke.pointer(e, 'pointerup', 0.8); })()`);
      await at(duration * 0.8, 'a later press');
      return { want: [0.3, 0.3, 0.7].map((f) => Math.round(f * duration * 1000) / 1000), first, otherPointer: other, second };
    });
    await this.step('timeline: presses on the lane headers and with another button do not move the time', async () => {
      const before = await at(duration * 0.8, 'before');
      await this.page.js(`(() => {
        for (const el of [document.querySelector('section.editor .heads .video-head'), ...document.querySelectorAll('section.editor .heads .audio-head')]) {
          __smoke.pointer(el, 'pointerdown', 0.3);
          __smoke.pointer(el, 'pointerup', 0.3);
        }
        const v = ${lane('.row.video')};
        __smoke.pointer(v, 'pointerdown', 0.3, { button: 2, buttons: 2 });
        __smoke.pointer(v, 'pointerup', 0.3, { button: 2 });
      })()`);
      await sleep(500);
      const n = await at(duration * 0.8, 'after the header presses');
      return { before: fmt(before), after: fmt(n) };
    });
    // Keys and clicks go to the page through the debugging protocol, never to the system.
    await this.step('editor: Space plays and pauses after a click on Mute, and no focus ring shows', async () => {
      const state = () =>
        this.page.js(`(() => {
          const mute = document.querySelector('section.editor .heads .mute');
          const a = document.activeElement;
          return { playing: !document.querySelector('section.editor video').paused, muted: mute.getAttribute('aria-pressed') === 'true', ring: document.documentElement.hasAttribute('data-focus-ring'), focus: a?.tagName ?? null };
        })()`);
      const space = async () => {
        const key = { key: ' ', code: 'Space', windowsVirtualKeyCode: 32 };
        await this.page.send('Input.dispatchKeyEvent', { type: 'keyDown', text: ' ', ...key });
        await this.page.send('Input.dispatchKeyEvent', { type: 'keyUp', ...key });
        await sleep(400);
        return state();
      };
      const start = await state();
      const at = await this.page.js(`(() => { const r = document.querySelector('section.editor .heads .mute').getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()`);
      const click = async () => {
        for (const type of ['mousePressed', 'mouseReleased']) {
          await this.page.send('Input.dispatchMouseEvent', { type, ...at, button: 'left', buttons: type === 'mousePressed' ? 1 : 0, clickCount: 1 });
        }
        await sleep(200);
        return state();
      };
      const clicked = await click();
      const first = await space();
      const second = await space();
      const seen = { start, clicked, first, second };
      if (start.playing || clicked.muted === start.muted) throw new Error(`the click did not mute: ${JSON.stringify(seen)}`);
      if (!first.playing || second.playing) throw new Error(`Space did not play and pause: ${JSON.stringify(seen)}`);
      if (first.muted !== clicked.muted || second.muted !== clicked.muted) throw new Error(`Space pressed Mute: ${JSON.stringify(seen)}`);
      if (first.ring || second.ring) throw new Error(`a focus ring shows: ${JSON.stringify(seen)}`);
      const back = await click(); // the lane as it was, for the export
      if (back.muted !== start.muted) throw new Error(`Mute did not go back: ${JSON.stringify(back)}`);
      return seen;
    });
    await this.step('window: the browser menu does not open on a right-click', async () => {
      const r = await this.page.js(`(() => {
        const open = (el) => el.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
        return { preview: open(document.querySelector('section.editor video')), field: open(document.querySelector('section.editor .heads input')) };
      })()`);
      if (r.preview || !r.field) throw new Error(`browser menu allowed: ${JSON.stringify(r)}`);
      return r;
    });
  }

  /**
   * Settings, Audio: the Game track records an output device (`An output`) and goes back to
   * `All apps except Comms`. The recorder listens to the default output for a few seconds;
   * nothing is saved from it. The recorder's settings are compared before and after: the test
   * leaves them as it found them.
   */
  async audioOutput() {
    const settingsGet = async () => {
      const s = await this.page.invoke('daemon_request', { method: 'settings.get', params: {} });
      return s?.settings ?? s;
    };
    // The Game block's rows and status, read in the page.
    const GAME = `(() => {
      const sec = document.getElementById('settings-audio');
      const group = sec?.querySelector('[aria-label="Game track source"]')?.closest('.group');
      if (!group) return null;
      const row = (label) => [...group.querySelectorAll('.row')].find((r) => r.querySelector('.name')?.innerText.trim() === label) ?? null;
      const never = row('Never record');
      const output = row('Output');
      const select = output?.querySelector('select');
      return {
        status: group.querySelector('.track-status')?.innerText.trim() ?? '',
        sources: [...group.querySelectorAll('[aria-label="Game track source"] [role="radio"]')].map((b) => ({ label: b.innerText.trim(), checked: b.getAttribute('aria-checked') === 'true', disabled: b.disabled })),
        never: never ? [...never.querySelectorAll('[role="group"] button[aria-label^="Remove "]')].map((b) => b.getAttribute('aria-label').slice(7)) : null,
        options: select ? [...select.options].map((o) => o.text) : null,
        help: output?.querySelector('.below .help')?.innerText.trim() ?? null,
        neverHelp: never?.querySelector('.label-cell .help')?.innerText.trim() ?? null,
      };
    })()`;
    const pick = (label) =>
      this.page.js(`(() => { const b = [...document.querySelectorAll('#settings-audio [aria-label="Game track source"] [role="radio"]')].find((x) => x.innerText.trim() === ${JSON.stringify(label)}); if (!b || b.disabled) return false; b.click(); return true; })()`);

    let before = null;
    let shownBefore = null;
    await this.step('Audio: Game Source and Comms Source have two options each', async () => {
      await this.settingsSection('audio');
      before = await settingsGet();
      if (!before?.audio?.game) throw new Error(`settings.get has no audio.game: ${JSON.stringify(before).slice(0, 200)}`);
      shownBefore = await this.page.until(`(() => { const g = ${GAME}; return g && g.sources.length && g.sources.every((s) => !s.disabled) && g.never ? g : null; })()`, 10_000, 'the Game block is not ready', this.win);
      const comms = await this.page.js(`[...document.querySelectorAll('#settings-audio [aria-label="Comms track source"] [role="radio"]')].map((b) => b.innerText.trim())`);
      const game = shownBefore.sources.map((s) => s.label);
      if (JSON.stringify(game) !== JSON.stringify(['All apps except Comms', 'An output'])) throw new Error(`Game sources ${JSON.stringify(game)}`);
      if (JSON.stringify(comms) !== JSON.stringify(['Chosen apps', 'An output'])) throw new Error(`Comms sources ${JSON.stringify(comms)}`);
      if (before.audio.game.source !== 'all_other') throw new Error(`the test profile starts with audio.game.source ${before.audio.game.source}, expected all_other`);
      if (before.audio.game.exclude.length !== 0 || shownBefore.never.length !== 0) throw new Error(`the Never record list starts with ${JSON.stringify(before.audio.game.exclude)}`);
      if (!/audio routers/i.test(shownBefore.neverHelp ?? '')) throw new Error(`Never record help line ${JSON.stringify(shownBefore.neverHelp)}`);
      return { game, comms, neverRecord: shownBefore.never.length };
    });
    if (!before || !shownBefore) return;

    let devices = null;
    await this.step('choose An output for Game: the Output Select lists every output plus Default', async () => {
      devices = await this.page.invoke('daemon_request', { method: 'audio.render_devices', params: {} });
      if (!Array.isArray(devices)) throw new Error(`audio.render_devices answered ${JSON.stringify(devices).slice(0, 200)}`);
      if (!(await pick('An output'))) throw new Error('no enabled "An output" segment');
      const g = await this.page.until(`(() => { const g = ${GAME}; return g && g.options && g.options.length === ${devices.length + 1} ? g : null; })()`, 5_000, `no Output Select with ${devices.length + 1} entries`, this.win);
      if (!g.options[0].startsWith('Default')) throw new Error(`the first entry is ${JSON.stringify(g.options[0])}`);
      if (g.never !== null) throw new Error('the Never record list is still shown');
      if (g.help !== 'Records all audio played on this output device.') throw new Error(`help line ${JSON.stringify(g.help)}`);
      return { outputs: devices.length, first: g.options[0], neverRecordHidden: true };
    });
    await this.step('the recorder records the output: settings.get has audio.game.source "device"', async () => {
      const end = Date.now() + 5_000;
      let s;
      while (Date.now() < end) {
        s = await settingsGet();
        if (s?.audio?.game?.source === 'device') return { source: 'device', device: s.audio.game.device };
        await sleep(250);
      }
      throw new Error(`audio.game.source is ${s?.audio?.game?.source} after 5 s`);
    });
    await this.step('the Game status names the output (not empty, not Off)', async () => {
      const g = await this.page.until(
        `(() => { const g = ${GAME}; return g && g.status && g.status !== 'Off' && g.status !== ${JSON.stringify(shownBefore.status)} ? g : null; })()`,
        10_000,
        'the Game status did not change to a name',
        this.win,
      );
      const def = devices?.find((d) => d.is_default);
      return { status: g.status, before: shownBefore.status, defaultOutput: def?.name ?? null };
    });
    await this.step('back to All apps except Comms: the Never record list is back unchanged', async () => {
      if (!(await pick('All apps except Comms'))) throw new Error('no enabled "All apps except Comms" segment');
      const g = await this.page.until(`(() => { const g = ${GAME}; return g && g.never ? g : null; })()`, 5_000, 'the Never record list did not come back', this.win);
      if (JSON.stringify(g.never) !== JSON.stringify(shownBefore.never)) throw new Error(`the list was ${JSON.stringify(shownBefore.never)}, now ${JSON.stringify(g.never)}`);
      if (g.options !== null) throw new Error('the Output Select is still shown');
      return `${g.never.length} apps`;
    });
    await this.step("the recorder's settings are as the test found them", async () => {
      const end = Date.now() + 5_000;
      let s;
      while (Date.now() < end) {
        s = await settingsGet();
        if (JSON.stringify(s) === JSON.stringify(before)) return { 'audio.game': s.audio.game.source, device: s.audio.game.device, exclude: s.audio.game.exclude.length };
        await sleep(250);
      }
      throw new Error(`settings differ: before ${JSON.stringify(before.audio.game)}, now ${JSON.stringify(s?.audio?.game)}`);
    });
  }

  async subscriptions() {
    return this.step('change the subscriptions through daemon_subscribe', async () => {
      const sets = [['status', 'clips', 'stats'], ['status', 'clips', 'stats', 'meters'], [], ['status', 'clips'], ['status', 'clips', 'meters']];
      for (const topics of sets) {
        await this.page.invoke('daemon_subscribe', { topics });
        await sleep(400);
        if (!alive(this.win)) throw new Error(`the window exited after ${JSON.stringify(topics)}`);
      }
      const c = await this.page.invoke('daemon_connection');
      if (!c.connected) throw new Error('not connected after the changes');
      return `${sets.length} changes, still connected`;
    });
  }

  /** The frameless window and its top bar (ui-spec 4, 4.2). */
  async windowChrome() {
    await this.step('no native title bar (the client area starts at the window top)', async () => {
      const f = windowFrame(this.win.child.pid);
      if (f.title !== 'Yoink') throw new Error(`window title ${JSON.stringify(f.title)}, expected "Yoink"`);
      if (!(f.gap >= 0 && f.gap < 8)) throw new Error(`the client area starts ${f.gap} px below the window top`);
      const hex = f.border === null ? 'not readable' : '#' + [0, 8, 16].map((s) => ((f.border >> s) & 0xff).toString(16).padStart(2, '0')).join('').toUpperCase();
      return { title: f.title, clientTopBelowWindowTop: f.gap, dwmBorderColor: hex };
    });
    await this.step('the three window controls with their accessible names', async () => {
      const labels = await this.page.js(`__smoke.controls().map((b) => b.getAttribute('aria-label'))`);
      if (JSON.stringify(labels) !== JSON.stringify(['Minimize', 'Maximize', 'Close'])) throw new Error(`controls ${JSON.stringify(labels)}`);
      return labels;
    });
    await this.step('the top bar drags; no tab, status pill or window control does', async () => {
      const r = await this.page.js(`(() => {
        const bar = document.querySelector('header.topbar');
        const want = ['header.topbar', 'header.topbar .left', 'header.topbar .right', 'header.topbar .brand .wordmark', 'header.topbar .brand svg'];
        const notDragging = want.filter((s) => { const e = document.querySelector(s); return !e || !__smoke.drags(e); });
        const controls = [...bar.querySelectorAll('nav.tabs, nav.tabs *, .status, .status *, .controls, .controls *')];
        const dragging = controls.filter((e) => __smoke.drags(e)).map((e) => e.tagName + '.' + (e.getAttribute('class') ?? ''));
        return { notDragging, dragging, checked: controls.length, regions: bar.querySelectorAll('[data-tauri-drag-region]').length + (bar.hasAttribute('data-tauri-drag-region') ? 1 : 0) };
      })()`);
      if (r.notDragging.length) throw new Error(`these do not drag: ${r.notDragging.join(', ')}`);
      if (r.dragging.length) throw new Error(`these drag: ${r.dragging.join(', ')}`);
      if (r.checked < 10) throw new Error(`only ${r.checked} control elements found`);
      return `${r.regions} drag regions; ${r.checked} control elements, none drags`;
    });
    await this.step('Maximize maximizes the window and becomes Restore', async () => {
      if (await this.page.js(`__smoke.isMaximized()`)) throw new Error('already maximized');
      await this.page.js(`__smoke.controls()[1].click()`);
      await this.page.until(`__smoke.isMaximized()`, 5_000, 'isMaximized stayed false', this.win);
      const r = await this.page.until(
        `(() => { const b = __smoke.controls()[1]; if (b.getAttribute('aria-label') !== 'Restore') return null; const corner = document.elementFromPoint(innerWidth - 1, 0)?.closest('button')?.getAttribute('aria-label'); return { label: 'Restore', cornerButton: corner ?? null, viewport: innerWidth + 'x' + innerHeight }; })()`,
        5_000,
        'the button did not become Restore',
        this.win,
      );
      if (r.cornerButton !== 'Close') throw new Error(`the top right corner is ${r.cornerButton}, not Close`);
      return r;
    });
    await this.step('Restore restores the window and becomes Maximize', async () => {
      await this.page.js(`__smoke.controls()[1].click()`);
      await this.page.until(`__smoke.isMaximized().then((m) => !m)`, 5_000, 'isMaximized stayed true', this.win);
      return this.page.until(
        `__smoke.controls()[1].getAttribute('aria-label') === 'Maximize' ? { label: 'Maximize', viewport: innerWidth + 'x' + innerHeight } : null`,
        5_000,
        'the button did not become Maximize',
        this.win,
      );
    });
  }

  /** The page's size (CSS pixels, logical) is `w` x `h`. */
  async viewportIs(what, w, h) {
    return this.step(what, async () => {
      const v = await this.page.js(`[innerWidth, innerHeight]`);
      if (Math.abs(v[0] - w) > 1 || Math.abs(v[1] - h) > 1) throw new Error(`the page is ${v[0]} x ${v[1]}, expected ${w} x ${h}`);
      return `${v[0]} x ${v[1]}`;
    });
  }

  async pageErrors() {
    const ex = this.page?.exceptions ?? [];
    const ce = this.page?.consoleErrors ?? [];
    if (ex.length || ce.length) report('fail', 'no uncaught exception or console error in the page', { exceptions: ex.slice(0, 5), console: ce.slice(0, 5) });
    else if (this.page) report('ok', 'no uncaught exception or console error in the page');
  }

  /** Closes the window: WM_CLOSE (taskkill without /F) first, then ends the process. */
  async close() {
    this.page?.close();
    const rec = this.win;
    if (!alive(rec)) return report('fail', 'close the window', `it had already exited ${JSON.stringify(rec.exit)}`);
    const pid = rec.child.pid;
    spawnSync('taskkill.exe', ['/PID', String(pid)], { stdio: 'ignore', windowsHide: true });
    const end = Date.now() + 15_000;
    while (Date.now() < end && alive(rec)) await sleep(200);
    if (!alive(rec)) return report('ok', 'close the window (WM_CLOSE)', `exit code ${rec.exit.code}`);
    terminate(pid);
    await waitExit(pid, 5_000);
    report('fail', 'close the window (WM_CLOSE)', 'it did not exit within 15 s; ended by process id');
  }

  /** Closes the window with the page's own Close button (the close request, as WM_CLOSE). */
  async closeWithButton() {
    const rec = this.win;
    const name = "close the window with the top bar's Close button";
    if (!alive(rec)) return report('fail', name, `it had already exited ${JSON.stringify(rec.exit)}`);
    try {
      // Clicked a moment after the evaluation returns, so the answer is not lost with the page.
      const label = await this.page.js(`(() => { const b = __smoke.controls()[2]; setTimeout(() => b.click(), 100); return b.getAttribute('aria-label'); })()`);
      if (label !== 'Close') throw new Error(`the third control is ${label}`);
    } catch (e) {
      report('fail', name, String(e.message || e));
    }
    const end = Date.now() + 15_000;
    while (Date.now() < end && alive(rec)) await sleep(200);
    this.page?.close();
    if (alive(rec)) {
      terminate(rec.child.pid);
      await waitExit(rec.child.pid, 5_000);
      return report('fail', name, 'it did not exit within 15 s; ended by process id');
    }
    if (rec.exit.code !== 0) return report('fail', name, `exit code ${rec.exit.code}`);
    report('ok', name, `exit code ${rec.exit.code}`);
  }
}

// ---------------------------------------------------------------------------------------------
// Main

let dataDir = null;
let baseEnv = null;
let ffmpeg = null;
/** The local server offering the made-up update. */
let updateServer = null;
/** How many times a step made the update server fail on purpose (one ERROR line each in the log). */
let expectedUpdaterErrors = 0;
const UPDATER_ENDPOINT_ERROR = /ERROR \[tauri_plugin_updater::updater\] update endpoint did not respond with a successful status code/;

/**
 * Exporting several clips (ui-spec 5.5): the synthetic clip (`sel`) and its copy selected with
 * their checks, exported at 10 MB from the selection bar's popover, the two files checked in the
 * export folder, then Done and Clear. Never the clipboard and never Show in folder.
 */
async function batchExport(run, win, sel, ffmpegOk) {
  const names = [
    'select both clips with their checks',
    'export both at 10 MB from the selection bar',
    'both exported files exist and are at most 10 MB',
    'done, then clear the selection',
  ];
  if (ffmpegOk === false) {
    for (const n of names) report('skip', n, 'the window reports FFmpeg as not usable');
    return;
  }
  const page = () => run.page;
  const sel2 = `[role="option"][data-path$=${JSON.stringify('\\' + CLIP2_NAME)}]`;
  const bar = `document.querySelector('.bar-slot .bar')`;
  await run.step(names[0], async () => {
    await page().until(`document.querySelector(${JSON.stringify(sel2)}) ? true : null`, 10_000, 'the copy is not listed', win);
    // Only the clips that are not selected yet: a click on a selected clip's check takes it out.
    await page().js(
      `(() => { for (const s of [${JSON.stringify(sel)}, ${JSON.stringify(sel2)}]) { const c = document.querySelector(s); if (c.getAttribute('aria-selected') !== 'true') c.querySelector('.check').click(); } })()`,
    );
    return page().until(`(() => { const b = ${bar}; return b && /\\b2 selected\\b/.test(__smoke.text(b)) ? __smoke.text(b) : null; })()`, 5_000, 'the selection bar does not say 2 selected', win);
  });
  let exportDir = null;
  let before = new Set();
  await run.step(names[1], async () => {
    exportDir = (await page().invoke('export_defaults'))?.dir ?? null;
    if (!exportDir) throw new Error('no export folder');
    before = new Set(existsSync(exportDir) ? readdirSync(exportDir) : []);
    await page().js(`__smoke.button(${bar}, /^Export…$/).click()`);
    const pop = `[...document.querySelectorAll('[role="dialog"][aria-label="Export clips"]')].find((d) => d.matches(':popover-open'))`;
    const tile = await page().until(
      `(() => { const p = ${pop}; if (!p) return null; const t = [...p.querySelectorAll('[role="radio"]')].find((x) => /^10 MB\\b/.test(__smoke.text(x))); if (!t) return null; t.click(); return t.getAttribute('aria-checked') === 'true' ? __smoke.text(t) : null; })()`,
      10_000,
      'the 10 MB tile could not be chosen',
      win,
    );
    // Never the clipboard: the seeded settings turn the copy off; make sure the box agrees.
    const copy = await page().js(
      `(() => { const p = ${pop}; const c = [...(p?.querySelectorAll('input[type="checkbox"]') ?? [])].find((i) => /clipboard/i.test(i.closest('label')?.innerText ?? '')); if (c?.checked) c.click(); return c ? c.checked : 'no checkbox'; })()`,
    );
    if (copy !== false) throw new Error(`the clipboard box is ${copy}; not exporting`);
    await page().until(
      `(() => { const b = __smoke.button(${pop}, /^Export 2 clips$/); if (!b || b.disabled) return null; b.click(); return true; })()`,
      30_000,
      'the Export 2 clips button is missing or disabled',
      win,
    );
    const end = await page().until(
      `(() => { const r = document.querySelector('.bar-slot .result[role="status"]'); return r ? __smoke.text(r) : null; })()`,
      240_000,
      'the export of the two clips did not finish',
      win,
    );
    if (!/^Saved 2 clips\b/.test(end)) throw new Error(`the bar says: ${end}`);
    return { preset: tile, result: end };
  });
  await run.step(names[2], async () => {
    if (!exportDir) throw new Error('no export folder');
    const rel = path.relative(dataDir, exportDir);
    if (rel.startsWith('..') || path.isAbsolute(rel)) throw new Error(`the export folder is outside the data folder: ${exportDir}`);
    const added = readdirSync(exportDir).filter((n) => !before.has(n));
    const left = added.filter((n) => n.includes('.yoink-') || n.includes('.part'));
    if (left.length > 0) throw new Error(`partial files left: ${left.join(', ')}`);
    const files = added.filter((n) => n.toLowerCase().endsWith('.mp4'));
    if (files.length !== 2) throw new Error(`${files.length} new files: ${added.join(', ')}`);
    return files.map((n) => {
      const size = statSync(path.join(exportDir, n)).size;
      if (size > EXPORT_LIMIT) throw new Error(`${n}: ${size} bytes, more than ${EXPORT_LIMIT}`);
      if (size < 1000) throw new Error(`${n}: ${size} bytes, suspiciously small`);
      return `${n}, ${size} bytes`;
    });
  });
  await run.step(names[3], async () => {
    await page().js(`__smoke.button(${bar}, /^Done$/)?.click()`);
    await page().until(`(() => { const b = ${bar}; return b && /\\b2 selected\\b/.test(__smoke.text(b)) ? true : null; })()`, 5_000, 'Done did not return to the selection', win);
    await page().js(`__smoke.button(${bar}, /^Clear selection$/).click()`);
    return page().until(`${bar} ? null : 'the bar is gone'`, 5_000, 'the selection bar is still there', win);
  });
}

/**
 * Saving a trim into the file (ui-spec 6.3, D-65): a clip in Yoink's own form is trimmed with a
 * key, saved as a new clip (the clip itself must not change) and then in place (it must be
 * shorter, and the editor shows the new one). Its picture can start at a full second only, so a
 * trim from 2.5 s keeps the part from 2 s. Then it is cropped to a square with FFmpeg, in place.
 */
async function saveEdits(run, win) {
  const page = () => run.page;
  const dir = path.join(dataDir, 'clips', 'Desktop');
  const file = path.join(dir, 'Trim me.mp4');
  const copy = path.join(dir, 'Trim me (2).mp4');
  const card = `[...document.querySelectorAll('dialog[open]')].find((d) => /^Save (trim|crop)/.test(__smoke.text(d)))`;
  const key = async (k, code, modifiers = 0) => {
    const ev = { key: k, code: `Key${k.toUpperCase()}`, windowsVirtualKeyCode: code, modifiers };
    await page().send('Input.dispatchKeyEvent', { type: 'rawKeyDown', ...ev });
    await page().send('Input.dispatchKeyEvent', { type: 'keyUp', ...ev });
  };
  const length = (want, what) =>
    page().until(
      `(() => {
        const v = document.querySelector('section.editor video');
        const mutes = [...document.querySelectorAll('section.editor button.mute')];
        return v && v.readyState >= 2 && mutes.length === 3 && Math.abs(v.duration - ${want}) < 0.1 ? Math.round(v.duration * 100) / 100 : null;
      })()`,
      30_000,
      what,
      win,
    );
  const bytes = () => crypto.createHash('sha256').update(readFileSync(file)).digest('hex');
  let before = null;
  await run.step('trim: a clip in the form Yoink records opens in the editor; Save… waits for a trim', async () => {
    makeYoinkClip(ffmpeg, file);
    before = bytes();
    await page().js(`[...document.querySelectorAll('nav.tabs button')].find((x) => x.innerText.trim() === 'Settings').click()`);
    await sleep(300);
    await page().js(`[...document.querySelectorAll('nav.tabs button')].find((x) => x.innerText.trim() === 'Clips').click()`);
    const sel = JSON.stringify(`[role="option"][data-path$=${JSON.stringify('\\Trim me.mp4')}]`);
    await page().until(`(() => { const c = document.querySelector(${sel}); if (!c) return null; c.click(); return true; })()`, 10_000, 'the clip is not listed', win);
    const duration = await length(6.4, 'the editor did not become ready');
    const disabled = await page().js(`__smoke.button(document.querySelector('header .header'), /^Save…$/).disabled`);
    if (!disabled) throw new Error('Save… is enabled without a trim');
    return { duration };
  });
  if (!before) return;
  const openCard = async (press) => {
    await press();
    return page().until(
      `(() => { const c = ${card}; const b = c && __smoke.button(c, /^Save$/); return b && !b.disabled ? __smoke.text(c) : null; })()`,
      10_000,
      'the card did not offer to save',
      win,
    );
  };
  await run.step('trim: from 2.5 s, saved as a new clip; the clip itself does not change', async () => {
    await page().js(`(() => { const el = document.querySelector('section.editor .well .row.video .axis'); __smoke.pointer(el, 'pointerdown', 2.5 / 6.4); __smoke.pointer(el, 'pointerup', 2.5 / 6.4); })()`);
    await sleep(500);
    await key('i', 73);
    const text = await openCard(() =>
      page().until(`(() => { const b = __smoke.button(document.querySelector('header .header'), /^Save…$/); if (b.disabled) return null; b.click(); return true; })()`, 5_000, 'Save… stays disabled', win),
    );
    if (!/Permanent\./.test(text) || !/0:04\.40/.test(text)) throw new Error(`the card says: ${text}`);
    await page().js(`__smoke.button(${card}, /^Save as new clip$/).click()`);
    await page().until(
      `(() => { const c = ${card}; const e = c?.querySelector('[role="alert"]'); if (e) throw new Error('the card says: ' + __smoke.text(e)); return c ? null : true; })()`,
      15_000,
      'the card did not close',
      win,
    );
    if (!existsSync(copy)) throw new Error('no new clip');
    if (bytes() !== before) throw new Error('the clip itself changed');
    return { card: text, new: `${statSync(copy).size} bytes`, clip: `${statSync(file).size} bytes` };
  });
  await run.step('trim: saved in place; the file is the new one, and the editor shows it', async () => {
    const was = statSync(file).size;
    await openCard(() => key('s', 83, 2));
    await page().js(`__smoke.button(${card}, /^Save$/).click()`);
    const duration = await length(4.4, 'the editor does not show the shorter clip');
    if (statSync(file).size >= was) throw new Error('the file is not smaller');
    // The same cut twice is the same file but for the clip's id.
    if (statSync(file).size !== statSync(copy).size) throw new Error('the two cuts differ in size');
    const left = readdirSync(dir).filter((n) => n.endsWith('.part'));
    if (left.length > 0) throw new Error(`partial files left: ${left.join(', ')}`);
    const disabled = await page().js(`__smoke.button(document.querySelector('header .header'), /^Save…$/).disabled`);
    if (!disabled) throw new Error('the trim is still there');
    return { duration, bytes: `${was} -> ${statSync(file).size}` };
  });
  await run.step('crop: to a square, saved in place; the file and the editor have the square picture', async () => {
    await key('c', 67);
    const bar = `document.querySelector('section.editor [role="region"][aria-label="Crop"]')`;
    await page().until(`(() => { const b = ${bar} && __smoke.button(${bar}, /^1:1$/); if (!b) return null; b.click(); return true; })()`, 5_000, 'crop mode did not open', win);
    await page().until(`/360 × 360/.test(__smoke.text(${bar})) ? true : null`, 5_000, 'the frame is not a square', win);
    await page().js(`__smoke.button(${bar}, /^Done$/).click()`);
    const text = await openCard(() => key('s', 83, 2));
    if (!/^Save crop/.test(text) || !/640 × 360.*360 × 360/.test(text)) throw new Error(`the card says: ${text}`);
    await page().js(`__smoke.button(${card}, /^Save$/).click()`);
    const picture = await page().until(
      `(() => {
        const e = ${card}?.querySelector('[role="alert"]');
        if (e) throw new Error('the card says: ' + __smoke.text(e));
        const v = document.querySelector('section.editor video');
        return v && v.readyState >= 2 && v.videoWidth === 360 ? { width: v.videoWidth, height: v.videoHeight, duration: v.duration } : null;
      })()`,
      30_000,
      'the editor does not show the cropped clip',
      win,
    );
    if (picture.height !== 360 || Math.abs(picture.duration - 4.4) > 0.05) throw new Error(JSON.stringify(picture));
    const left = readdirSync(dir).filter((n) => n.endsWith('.part'));
    if (left.length > 0) throw new Error(`partial files left: ${left.join(', ')}`);
    return picture;
  });
  await run.step('trim: the library lists both clips with their new lengths and pictures', async () => {
    await page().js(`__smoke.button(document.querySelector('header .header'), /^Clips/).click()`);
    await page().until(`document.querySelector('nav.tabs') ? true : null`, 10_000, 'the library did not come back', win);
    const clips = (await page().invoke('library_list')).clips.filter((c) => /^Trim me/.test(c.file_name));
    const seen = clips.map((c) => ({ file: c.file_name, duration: c.duration_s, width: c.width, id: c.clip_id }));
    if (seen.length !== 2 || seen.some((c) => Math.abs(c.duration - 4.4) > 0.05) || seen[0].id === seen[1].id || seen.find((c) => c.file === 'Trim me.mp4')?.width !== 360 || seen.find((c) => c.file !== 'Trim me.mp4')?.width !== 640) throw new Error(JSON.stringify(seen));
    return seen;
  });
}

async function runA() {
  header('Run A: the recorder is running when the window starts');
  // The clip is in place before anything starts.
  const clipPath = path.join(dataDir, 'clips', 'Desktop', CLIP_NAME);
  let haveClip = false;
  if (!ffmpeg) {
    report('skip', 'synthetic clip made with FFmpeg', 'FFmpeg not found next to the programs or on PATH');
  } else {
    try {
      const size = makeClip(ffmpeg, clipPath);
      copyFileSync(clipPath, path.join(path.dirname(clipPath), CLIP2_NAME));
      haveClip = true;
      report('ok', 'synthetic clip made with FFmpeg', `${CLIP_NAME} and a copy, ${size} bytes each`);
    } catch (e) {
      report('fail', 'synthetic clip made with FFmpeg', String(e.message || e));
    }
  }

  const daemon = start(DAEMON_EXE, {}, 'yoinkd.exe (run A)');
  const daemonLog = path.join(dataDir, 'local', 'logs', 'yoinkd.log');
  {
    const end = Date.now() + 30_000;
    let ok = false;
    while (Date.now() < end && alive(daemon)) {
      if (existsSync(daemonLog) && readFileSync(daemonLog, 'utf8').includes('state: Buffering')) {
        ok = true;
        break;
      }
      await sleep(250);
    }
    if (!ok) {
      report('fail', 'recorder started and buffering', alive(daemon) ? 'no "state: Buffering" in yoinkd.log within 30 s' : `yoinkd.exe exited ${JSON.stringify(daemon.exit)}`);
      return;
    }
    report('ok', 'recorder started and buffering', `pid ${daemon.child.pid}`);
  }

  const win = start(
    UI_EXE,
    { YOINK_TEST_WEBVIEW_PORT: String(opts.port), YOINK_TEST_UPDATE_URL: updateServer.url, YOINK_TEST_UPDATE_PUBKEY: updateServer.key.publicKey },
    'yoink.exe (run A)',
  );
  const run = new Run(win);
  await run.open(opts.port);
  await run.connected();
  await run.viewportIs('first launch: the page is 1280 x 800', 1280, 800);
  await run.windowChrome();
  await run.appInfo();
  await run.font();
  await run.update(updateServer);
  await run.statusPopover();
  await run.tab('Settings');
  await run.settingsScroll();
  await run.updateSettings();
  await run.hotkeyMatches();
  await run.gameListHelp();
  await run.quality();
  await run.saveSound();
  await run.audioOutput();
  await run.subscriptions();
  await run.tab('Clips');

  // A clip through the whole pipeline.
  const page = () => run.page;
  // null: unknown (the status step did not run); the dependent steps then run and report
  // "not run" instead of a misleading skip.
  let ffmpegOk = null;
  if (haveClip) {
    await run.step("the window's FFmpeg status", async () => {
      const s = await page().invoke('ffmpeg_status');
      ffmpegOk = s?.found === true;
      return { found: s?.found, source: s?.source, encoders: s?.encoders, error: s?.error ?? undefined };
    });
    const sel = `[role="option"][data-path$=${JSON.stringify('\\' + CLIP_NAME)}]`;
    await run.step('the library lists the clip', () =>
      page().until(`(() => { const c = document.querySelector(${JSON.stringify(sel)}); return c ? __smoke.text(c) : null; })()`, 20_000, 'the clip is not listed', win),
    );
    if (ffmpegOk !== false) {
      await run.step('the clip has a thumbnail', () =>
        page().until(
          `(() => { const i = document.querySelector(${JSON.stringify(sel + ' .thumb img')}); return i && i.complete && i.naturalWidth > 0 ? i.naturalWidth + 'x' + i.naturalHeight : null; })()`,
          30_000,
          'no thumbnail image',
          win,
        ),
      );
    } else {
      report('skip', 'the clip has a thumbnail', 'the window reports FFmpeg as not usable');
    }
    await run.step('open the clip in the editor (a click in the page)', async () => {
      await page().js(`document.querySelector(${JSON.stringify(sel)}).click()`);
      return page().until(`document.querySelector('section.editor') ? 'editor shown' : null`, 10_000, 'the editor did not open', win);
    });
    await run.step('the editor is ready (video loaded, three lanes)', () =>
      page().until(
        `(() => {
          const notice = document.querySelector('section.editor .main [role="alert"], section.editor .main .notice');
          if (notice && /could not/.test(notice.innerText)) throw new Error('editor notice: ' + __smoke.text(notice));
          const v = document.querySelector('section.editor video');
          const mutes = [...document.querySelectorAll('section.editor button.mute')];
          if (!v || v.readyState < 2 || mutes.length < 3 || mutes.some((m) => m.disabled)) return null;
          return { duration: Math.round(v.duration * 10) / 10, size: v.videoWidth + 'x' + v.videoHeight, lanes: mutes.map((m) => m.getAttribute('aria-label')) };
        })()`,
        30_000,
        'the editor did not become ready',
        win,
      ),
    );
    await run.step('mute one track and un-mute it', async () => {
      const q = `document.querySelector('section.editor button.mute')`;
      await page().js(`${q}.click()`);
      await page().until(`${q}.getAttribute('aria-pressed') === 'true'`, 3_000, 'not muted', win);
      await sleep(500);
      await page().js(`${q}.click()`);
      await page().until(`${q}.getAttribute('aria-pressed') === 'false'`, 3_000, 'not un-muted', win);
      return page().js(`${q}.getAttribute('aria-label')`);
    });
    // Windows' per-app capture, which a call uses for a shared window's sound, reaches only the
    // direct children of yoink.exe: a WebView2 audio process would be out of its reach.
    await run.step("a shared window carries the clip's sound: no separate audio process while it plays", async () => {
      const space = async () => {
        const key = { key: ' ', code: 'Space', windowsVirtualKeyCode: 32 };
        await page().send('Input.dispatchKeyEvent', { type: 'keyDown', text: ' ', ...key });
        await page().send('Input.dispatchKeyEvent', { type: 'keyUp', ...key });
      };
      const v = `document.querySelector('section.editor video')`;
      await space();
      await page().until(`!${v}.paused && ${v}.currentTime > 0.5`, 5_000, 'the clip did not play', win);
      const found = webviewUtilities(win.child.pid);
      if (await page().js(`!${v}.paused`)) await space();
      await page().until(`${v}.paused`, 3_000, 'the clip did not pause', win);
      if (!found.length) throw new Error('no WebView2 utility process found; the check saw nothing');
      if (found.some((t) => /AudioService/.test(t))) throw new Error(`sound plays from a separate process: ${found.join(', ')}`);
      return found.join(', ');
    });
    await run.timelineScrub(CLIP_FPS);
    if (ffmpegOk === false) {
      for (const n of ['open the export panel', 'choose 10 MB and export', 'exported file exists and is at most 10 MB', 'close the export panel'])
        report('skip', n, 'the window reports FFmpeg as not usable');
    } else {
      await run.step('open the export panel', async () => {
        await page().js(`document.getElementById('editor-export-button').click()`);
        return page().until(`document.getElementById('export-panel') ? 'open' : null`, 5_000, 'no export panel', win);
      });
      let output = null;
      await run.step('choose 10 MB and export', async () => {
        const tile = await page().until(
          `(() => { const t = [...document.querySelectorAll('#export-panel [role="radio"]')].find((x) => /^10 MB\\b/.test(__smoke.text(x))); if (!t) return null; t.click(); return t.getAttribute('aria-checked') === 'true' ? __smoke.text(t) : (t.click(), null); })()`,
          10_000,
          'the 10 MB tile could not be chosen',
          win,
        );
        // Never the clipboard: the seeded settings turn the copy off; make sure the box agrees.
        const copy = await page().js(`(() => { const c = [...document.querySelectorAll('#export-panel input[type="checkbox"]')].find((i) => /clipboard/i.test(i.closest('label')?.innerText ?? '')); if (c?.checked) c.click(); return c ? c.checked : 'no checkbox'; })()`);
        if (copy !== false) throw new Error(`the clipboard box is ${copy}; not exporting`);
        await page().until(
          `(() => { const b = __smoke.button(document.querySelector('#export-panel .export-actions'), /^Export$/); if (!b || b.disabled) return null; b.click(); return true; })()`,
          15_000,
          'the Export button is missing or disabled',
          win,
        );
        const end = await page().until(
          `(() => {
            const a = document.querySelector('#export-panel .export-actions');
            const done = a?.querySelector('.result[role="status"] .file');
            if (done) return { output: done.getAttribute('title') };
            const failed = a?.querySelector('.failed');
            if (failed) return { failed: __smoke.text(failed) };
            return null;
          })()`,
          180_000,
          'the export did not finish',
          win,
        );
        if (end.failed) throw new Error(`export failed: ${end.failed}`);
        output = end.output;
        return { preset: tile, output: path.basename(output) };
      });
      await run.step('exported file exists and is at most 10 MB', async () => {
        if (!output) throw new Error('no output path');
        const rel = path.relative(dataDir, output);
        if (rel.startsWith('..') || path.isAbsolute(rel)) throw new Error(`the export went outside the data folder: ${output}`);
        const st = statSync(output);
        if (st.size > EXPORT_LIMIT) throw new Error(`${st.size} bytes, more than ${EXPORT_LIMIT}`);
        if (st.size < 1000) throw new Error(`${st.size} bytes, suspiciously small`);
        return `${rel}, ${st.size} bytes (source ${statSync(clipPath).size})`;
      });
      await run.step('close the export panel', async () => {
        await page().js(`(() => { const d = __smoke.button(document.querySelector('#export-panel .export-actions'), /^Done$/); d?.click(); })()`);
        await sleep(300);
        await page().js(`(() => { const c = document.querySelector('#export-panel .head button'); c?.click(); })()`);
        return page().until(`document.getElementById('export-panel') ? null : 'closed'`, 5_000, 'the panel is still open', win);
      });
    }
    await run.step('back to the library (the editor header Clips button)', async () => {
      await page().js(`__smoke.button(document.querySelector('header .header'), /^Clips/).click()`);
      return page().until(
        `(() => document.querySelector('nav.tabs') && document.querySelector(${JSON.stringify(sel)}) ? 'library shown, clip listed' : null)()`,
        10_000,
        'the library did not come back',
        win,
      );
    });
    await batchExport(run, win, sel, ffmpegOk);
    await saveEdits(run, win);
  } else {
    for (const n of ['the library lists the clip', 'the clip has a thumbnail', 'open the clip in the editor', 'export'])
      report('skip', n, 'no synthetic clip (FFmpeg missing or failed)');
  }

  await run.step('still alive 2 s later', async () => {
    await sleep(2000);
    return 'yes';
  });
  await run.pageErrors();
  await run.close();
  await sleep(1000);
  if (alive(daemon)) report('ok', 'the recorder still runs after the window closed', `pid ${daemon.child.pid}`);
  else report('fail', 'the recorder still runs after the window closed', `yoinkd.exe exited ${JSON.stringify(daemon.exit)}`);
  try {
    savedState = readWindowState();
    if (!savedState) throw new Error('no ui-state.json');
    if (savedState.maximized) throw new Error('saved as maximized after Restore');
    report('ok', 'the window state was saved', savedState);
  } catch (e) {
    savedState = null;
    report('fail', 'the window state was saved', String(e.message || e));
  }
}

/** ui-state.json as run A left it. */
let savedState = null;

async function runB() {
  header('Run B: the window starts the recorder (first launch)');
  const q = await quitRecorder();
  if (q.code === 0) report('ok', 'recorder quit (quit --wait 15)', q.out || 'exit 0');
  else {
    report('fail', 'recorder quit (quit --wait 15)', `exit ${q.code} ${q.out}`);
    return;
  }
  if (ours().some((p) => samePath(p.exe, DAEMON_EXE))) {
    report('fail', 'no recorder running before run B', 'a yoinkd.exe from --dir is still running');
    return;
  }

  const win = start(UI_EXE, { YOINK_TEST_WEBVIEW_PORT: String(opts.port) }, 'yoink.exe (run B)');
  const run = new Run(win);
  await run.open(opts.port);
  await run.connected();
  if (savedState) await run.viewportIs('the remembered size comes back', savedState.width, savedState.height);
  else report('fail', 'the remembered size comes back', 'run A saved no window state');
  await run.step('the window started yoinkd.exe from its folder', async () => {
    const d = ours().filter((p) => samePath(p.exe, DAEMON_EXE));
    if (!d.length) throw new Error('no yoinkd.exe from --dir is running');
    return `pid ${d.map((p) => p.pid).join(', ')}`;
  });
  await run.appInfo();
  await run.updateOff(updateServer);
  await run.statusPopover();
  await run.tab('Settings');
  await run.settingsScroll();
  await run.hotkeyMatches();
  await run.tab('Clips');
  await run.step('still alive 2 s later', async () => {
    await sleep(2000);
    return 'yes';
  });
  await run.pageErrors();
  await run.closeWithButton();
  await sleep(1000);
  const d = ours().filter((p) => samePath(p.exe, DAEMON_EXE));
  if (d.length) report('ok', 'the recorder still runs after the window closed', `pid ${d.map((p) => p.pid).join(', ')}`);
  else report('fail', 'the recorder still runs after the window closed', 'no yoinkd.exe from --dir is running');
  // Restored, saved and restored again without being moved: the same place and size.
  const after = readWindowState();
  const keys = ['x', 'y', 'width', 'height', 'maximized'];
  const same = savedState && after && keys.every((k) => after[k] === savedState[k]);
  if (same) report('ok', 'the window came back at the same place and size', keys.map((k) => `${k} ${after[k]}`).join(', '));
  else report('fail', 'the window came back at the same place and size', { runA: savedState, runB: after });
}

async function cleanup() {
  header('Clean-up');
  const q = await quitRecorder();
  report(q.code === 0 ? 'ok' : 'fail', 'test recorder asked to quit', `exit ${q.code}${q.out ? ' ' + q.out : ''}`);
  // Anything this script started (or that a window it started started) and that is still there.
  for (const [pid, rec] of started) {
    if (isRunning(pid) && rec.exit === null) {
      terminate(pid);
      await waitExit(pid, 5000);
      report('fail', `${rec.name} was still running`, `ended by process id ${pid}`);
    }
  }
  let left = ours();
  for (const p of left) {
    // The script refused to start while any program from --dir ran, so these are its own.
    terminate(p.pid);
    await waitExit(p.pid, 5000);
  }
  if (left.length) report('fail', 'no program from --dir is left running', `ended ${left.map((p) => `${path.basename(p.exe)} ${p.pid}`).join(', ')}`);
  left = ours();
  if (left.length) report('fail', 'no program from --dir is left running', `still running: ${left.map((p) => p.pid).join(', ')}`);
  else report('ok', 'no program from --dir is left running');

  // Logs.
  const logs = path.join(dataDir, 'local', 'logs');
  const checks = [
    ['yoink-ui.log', /panicked|\bERROR\b/],
    ['yoinkd.log', /\bERROR\b|panic/i],
  ];
  for (const [file, re] of checks) {
    const f = path.join(logs, file);
    if (!existsSync(f)) {
      report('fail', `${file} has no panic or ERROR line`, 'the log does not exist');
      continue;
    }
    const lines = readFileSync(f, 'utf8').split(/\r?\n/);
    const bad = [];
    // The lines the update steps caused on purpose, and no more of them than that.
    let allowed = file === 'yoink-ui.log' ? expectedUpdaterErrors : 0;
    lines.forEach((l, i) => {
      if (!re.test(l)) return;
      if (allowed > 0 && UPDATER_ENDPOINT_ERROR.test(l)) {
        allowed -= 1;
        return;
      }
      bad.push(l, ...(/panicked/.test(l) && lines[i + 1] ? [lines[i + 1]] : []));
    });
    if (bad.length) {
      report('fail', `${file} has no panic or ERROR line`, `${bad.length} line(s):`);
      for (const l of bad.slice(0, 12)) console.log('       ' + l.slice(0, 240));
    } else report('ok', `${file} has no panic or ERROR line`, `${lines.length} lines`);
  }
}

async function main() {
  // Refuse to start next to a running copy from --dir.
  const running = ours();
  if (running.length) {
    console.error(`smoke: a program from ${DIR} is already running (pid ${running.map((p) => p.pid).join(', ')}); stop it first`);
    process.exit(2);
  }
  // Refuse a port something already answers on (it could be another browser).
  try {
    await fetch(`http://127.0.0.1:${opts.port}/json/version`, { signal: AbortSignal.timeout(1000) });
    console.error(`smoke: port ${opts.port} is already in use; choose another with --port`);
    process.exit(2);
  } catch {
    // free
  }

  dataDir = mkdtempSync(path.join(os.tmpdir(), 'yoink-smoke-'));
  baseEnv = { ...process.env, YOINK_PROFILE: PROFILE, YOINK_DATA_DIR: dataDir };
  delete baseEnv.WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS;
  delete baseEnv.YOINK_TEST_WEBVIEW_PORT;
  delete baseEnv.YOINK_TEST_UPDATE_URL;
  delete baseEnv.YOINK_TEST_UPDATE_PUBKEY;
  updateServer = new UpdateServer();
  await updateServer.listen();
  // Settings: a hotkey no keyboard has, and never the clipboard after an export.
  mkdirSync(path.join(dataDir, 'config'), { recursive: true });
  writeFileSync(
    path.join(dataDir, 'config', 'settings.json'),
    JSON.stringify({ version: 1, replay: { hotkey: SMOKE_HOTKEY }, export: { copy_to_clipboard: false } }, null, 2),
  );
  ffmpeg = findFfmpeg();
  console.log(`smoke: programs ${DIR}`);
  console.log(`smoke: profile ${PROFILE}, data ${dataDir}, port ${opts.port}, FFmpeg ${ffmpeg ?? 'not found'}`);
  console.log(`smoke: made-up update ${UPDATE_VERSION} served at ${updateServer.url} (test key ${updateServer.key.keyId})`);

  try {
    await runA();
    await runB();
  } catch (e) {
    report('fail', 'smoke script', String(e.stack || e));
  } finally {
    await cleanup();
    updateServer.close();
  }

  if (opts.keep) console.log(`\nsmoke: data folder kept: ${dataDir}`);
  else {
    try {
      rmSync(dataDir, { recursive: true, force: true, maxRetries: 20, retryDelay: 250 });
    } catch (e) {
      report('fail', 'data folder deleted', String(e.message || e));
    }
    if (existsSync(dataDir)) report('fail', 'data folder deleted', dataDir);
  }

  const n = (s) => results.filter((r) => r.status === s).length;
  const secs = Math.round((Date.now() - t0) / 1000);
  console.log(`\nsmoke: ${n('ok')} ok, ${n('fail')} failed, ${n('skip')} skipped in ${secs} s`);
  console.log(n('fail') ? 'SMOKE FAILED' : 'SMOKE PASSED');
  process.exit(n('fail') ? 1 : 0);
}

await main();
