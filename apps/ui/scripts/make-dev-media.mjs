// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Development only: writes synthetic media for the mock editor into apps/ui/.dev-media/
// (git-ignored), using the FFmpeg on PATH. Run with `npm run dev:media`. Served by the dev
// server at /dev-media/ (vite.config.ts); never part of a build.
//
// editor.mp4: 20 s, 1280x720, 60 fps H.264 (`testsrc2` with the time and frame number burned in)
// and three AAC tracks at -30 dBFS: Game, a 220 Hz beep of 100 ms starting exactly on every
// whole second; Comms, 440 Hz bursts; Mic, silent for 10 s, then 660 Hz.
// long.mp4: the same idea for 10 minutes at 320x180, 30 fps (ruler and zoom checks).
// For each: the three extracted .m4a files (stream copy, as the backend makes them), a
// filmstrip sprite and the waveform peaks (100 per second) as JSON, plus manifest.json.

import { spawnSync } from 'node:child_process';
import { mkdirSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const out = resolve(dirname(fileURLToPath(import.meta.url)), '..', '.dev-media');
mkdirSync(out, { recursive: true });

/** -30 dBFS as a linear amplitude. */
const AMP = '0.0316';
const FONT = "C\\:/Windows/Fonts/consola.ttf";

function run(cmd, args, capture = false) {
  const r = spawnSync(cmd, args, { stdio: capture ? ['ignore', 'pipe', 'inherit'] : 'inherit', maxBuffer: 1 << 30 });
  if (r.error) throw new Error(`${cmd} could not be started: ${r.error.message}`);
  if (r.status !== 0) throw new Error(`${cmd} failed (exit ${r.status})`);
  return r.stdout;
}

const ffmpeg = (args, capture = false) => run('ffmpeg', ['-hide_banner', '-loglevel', 'error', '-y', ...args], capture);

function probeDuration(file) {
  const s = run('ffprobe', ['-v', 'error', '-show_entries', 'format=duration', '-of', 'csv=p=0', file], true);
  return Number(String(s).trim());
}

/** 100 peaks per second of one audio track, as the backend computes them. */
function peaks(file, track) {
  const pcm = ffmpeg(
    ['-i', file, '-map', `0:a:${track}`, '-vn', '-af', 'aresample=async=1:first_pts=0', '-ac', '1', '-ar', '8000', '-c:a', 'pcm_s16le', '-f', 's16le', 'pipe:1'],
    true,
  );
  const samples = new Int16Array(pcm.buffer, pcm.byteOffset, Math.floor(pcm.byteLength / 2));
  const values = [];
  for (let i = 0; i < samples.length; i += 80) {
    let m = 0;
    for (let j = i; j < Math.min(i + 80, samples.length); j++) m = Math.max(m, Math.min(32767, Math.abs(samples[j])));
    values.push(m);
  }
  return values;
}

function make({ name, seconds, width, height, fps, fontsize, strip }) {
  const file = join(out, `${name}.mp4`);
  const video =
    `testsrc2=size=${width}x${height}:rate=${fps},` +
    `drawtext=fontfile='${FONT}':text='%{pts\\:hms}  frame %{eif\\:n\\:d\\:5}':fontsize=${fontsize}:` +
    `fontcolor=white:box=1:boxcolor=black:x=w/8:y=h/16`;
  const tone = (expr) => `aevalsrc=exprs='${expr}':s=48000:c=stereo:d=${seconds}`;
  const tracks = [
    ['Game', `${AMP}*sin(2*PI*220*t)*lt(mod(t,1),0.1)`],
    ['Comms', `${AMP}*sin(2*PI*440*t)*lt(mod(t+0.5,3),0.8)`],
    ['Mic', `${AMP}*sin(2*PI*660*t)*gte(t,10)`],
  ];
  const args = ['-f', 'lavfi', '-i', video];
  for (const [, expr] of tracks) args.push('-f', 'lavfi', '-i', tone(expr));
  args.push('-map', '0:v', '-map', '1:a', '-map', '2:a', '-map', '3:a', '-t', String(seconds));
  args.push('-c:v', 'libx264', '-preset', 'veryfast', '-g', String(fps), '-pix_fmt', 'yuv420p');
  args.push('-c:a', 'aac', '-b:a', '128k');
  tracks.forEach(([title], i) => args.push(`-metadata:s:a:${i}`, `title=${title}`, `-metadata:s:a:${i}`, `handler_name=${title}`));
  args.push('-movflags', '+faststart', file);
  console.log(`dev-media: ${name}.mp4 (${seconds} s, ${width}x${height}, ${fps} fps)`);
  ffmpeg(args);

  const audio = tracks.map((_, i) => {
    const m4a = `${name}-a${i}.m4a`;
    ffmpeg(['-i', file, '-map', `0:a:${i}`, '-c', 'copy', '-movflags', '+faststart', '-f', 'mp4', join(out, m4a)]);
    return m4a;
  });

  const tiles = strip.tiles;
  const tileH = 72;
  const tileW = Math.round((width * tileH) / height / 2) * 2;
  ffmpeg([
    '-i', file, '-an', '-vf', `fps=1/${strip.interval},scale=${tileW}:${tileH},tile=${tiles}x1`,
    '-frames:v', '1', '-q:v', '4', '-update', '1', join(out, `${name}-strip.jpg`),
  ]);

  const peaksFile = `${name}-peaks.json`;
  writeFileSync(join(out, peaksFile), JSON.stringify({ per_second: 100, tracks: tracks.map((_, i) => peaks(file, i)) }));

  return {
    file: `${name}.mp4`,
    bytes: statSync(file).size,
    duration_s: probeDuration(file),
    fps,
    width,
    height,
    tracks: tracks.map(([title], i) => ({ name: title, audio: audio[i] })),
    strip: { file: `${name}-strip.jpg`, tiles, tile_width: tileW, tile_height: tileH, interval_s: strip.interval },
    peaks: peaksFile,
  };
}

const manifest = {
  editor: make({ name: 'editor', seconds: 20, width: 1280, height: 720, fps: 60, fontsize: 40, strip: { tiles: 20, interval: 1 } }),
  long: make({ name: 'long', seconds: 600, width: 320, height: 180, fps: 30, fontsize: 12, strip: { tiles: 30, interval: 20 } }),
};
writeFileSync(join(out, 'manifest.json'), JSON.stringify(manifest, null, 2));
console.log(`dev-media: written to ${out}`);
