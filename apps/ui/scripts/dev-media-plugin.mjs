// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries
// @ts-nocheck: Node code for the dev server; the UI's TypeScript setup has no Node types.

// Development only: serves apps/ui/.dev-media/ (made by `npm run dev:media`) at /dev-media/ with
// byte-range support, so the mock editor can play real media in a plain browser. A Vite plugin
// with `apply: 'serve'`: it does not exist in `vite build`.

import { createReadStream, statSync } from 'node:fs';
import { join, normalize, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const TYPES = {
  '.mp4': 'video/mp4',
  '.m4a': 'audio/mp4',
  '.jpg': 'image/jpeg',
  '.json': 'application/json',
};

/** `dir`: a file URL of the media folder. */
export function devMedia(dir) {
  const root = resolve(fileURLToPath(dir));
  return {
    name: 'yoink-dev-media',
    apply: 'serve',
    configureServer(server) {
      server.middlewares.use('/dev-media', (req, res, next) => {
        const url = new URL(req.url ?? '/', 'http://localhost');
        const name = decodeURIComponent(url.pathname).replace(/^\/+/, '');
        const file = normalize(join(root, name));
        if (!file.startsWith(root + sep)) return next();
        let size;
        try {
          const st = statSync(file);
          if (!st.isFile()) throw new Error('not a file');
          size = st.size;
        } catch {
          res.statusCode = 404;
          res.end('not found');
          return;
        }
        const ext = file.slice(file.lastIndexOf('.')).toLowerCase();
        res.setHeader('Content-Type', TYPES[ext] ?? 'application/octet-stream');
        res.setHeader('Accept-Ranges', 'bytes');
        res.setHeader('Cache-Control', 'no-cache');
        // The same origin serves the page; the header lets `crossOrigin = "anonymous"` media
        // elements behave as they do with Tauri's asset protocol.
        res.setHeader('Access-Control-Allow-Origin', '*');
        const range = /^bytes=(\d*)-(\d*)$/.exec(req.headers.range ?? '');
        let start = 0;
        let end = size - 1;
        if (range) {
          if (range[1] === '') {
            start = Math.max(0, size - Number(range[2]));
          } else {
            start = Number(range[1]);
            if (range[2] !== '') end = Math.min(end, Number(range[2]));
          }
          if (start > end || start >= size) {
            res.statusCode = 416;
            res.setHeader('Content-Range', `bytes */${size}`);
            res.end();
            return;
          }
          res.statusCode = 206;
          res.setHeader('Content-Range', `bytes ${start}-${end}/${size}`);
        }
        res.setHeader('Content-Length', String(end - start + 1));
        if (req.method === 'HEAD') {
          res.end();
          return;
        }
        createReadStream(file, { start, end }).pipe(res);
      });
    },
  };
}
