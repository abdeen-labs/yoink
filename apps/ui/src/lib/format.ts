// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Formatting helpers. Units are decimal (D-29): 1 MB = 1,000,000 bytes. Negative numbers use
// the ASCII hyphen, as the spec writes them ("-12.0 dB").

const KB = 1e3;
const MB = 1e6;
const GB = 1e9;
const TB = 1e12;

/**
 * Bytes in decimal units: `512 B`, `12 kB`, `76 MB`, `9.4 GB`. With `precise`, megabytes keep
 * one decimal (`19.2 MB`) for export results, where the difference to a target matters.
 */
export function formatBytes(bytes: number, opts: { precise?: boolean } = {}): string {
  if (!Number.isFinite(bytes) || bytes < 0) return '-';
  if (bytes < KB) return `${Math.round(bytes)} B`;
  if (bytes < MB) return `${Math.round(bytes / KB)} kB`;
  if (bytes < GB) {
    const mb = bytes / MB;
    return opts.precise ? `${mb.toFixed(1)} MB` : `${Math.round(mb)} MB`;
  }
  if (bytes < TB) return `${(bytes / GB).toFixed(1)} GB`;
  return `${(bytes / TB).toFixed(1)} TB`;
}

/** `used / limit MB` with both values in the limit's unit, as in `71 / 131 MB`. */
export function formatBytesOf(used: number, limit: number): string {
  if (limit >= GB) return `${(used / GB).toFixed(1)} / ${(limit / GB).toFixed(1)} GB`;
  return `${Math.round(used / MB)} / ${Math.round(limit / MB)} MB`;
}

function pad2(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}

/** Whole-second duration: `0:30`, `12:05`, `1:02:03`. Fractions are truncated. */
export function formatDuration(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) seconds = 0;
  const total = Math.floor(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return h > 0 ? `${h}:${pad2(m)}:${pad2(s)}` : `${m}:${pad2(s)}`;
}

/** Duration with hundredths and unpadded minutes: `0:18.20` (editor footer). */
export function formatDurationPrecise(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) seconds = 0;
  const cs = Math.floor(seconds * 100 + 1e-6);
  const m = Math.floor(cs / 6000);
  const s = Math.floor((cs % 6000) / 100);
  return `${m}:${pad2(s)}.${pad2(cs % 100)}`;
}

/** Timecode `MM:SS.cc` (transport): `00:12.34`. */
export function formatTimecode(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) seconds = 0;
  const cs = Math.floor(seconds * 100 + 1e-6);
  const m = Math.floor(cs / 6000);
  const s = Math.floor((cs % 6000) / 100);
  return `${pad2(m)}:${pad2(s)}.${pad2(cs % 100)}`;
}

/**
 * Gain or level in dB with one decimal and an explicit sign: `+3.5 dB`, `0.0 dB`, `-12.0 dB`;
 * `-∞ dB` for silence (`-Infinity`, or anything at or below `floor` when given).
 */
export function formatDb(db: number, floor = -Infinity): string {
  if (Number.isNaN(db) || db === -Infinity || db <= floor) return '-∞ dB';
  const r = Math.round(db * 10) / 10;
  if (r === 0) return '0.0 dB';
  return `${r > 0 ? '+' : '-'}${Math.abs(r).toFixed(1)} dB`;
}

/** The same value as words for assistive tech: `+3.5 decibels`, `minus infinity decibels`. */
export function dbValueText(db: number, floor = -Infinity): string {
  if (Number.isNaN(db) || db === -Infinity || db <= floor) return 'minus infinity decibels';
  const r = Math.round(db * 10) / 10;
  if (r === 0) return '0.0 decibels';
  return `${r > 0 ? '+' : '-'}${Math.abs(r).toFixed(1)} decibels`;
}

/**
 * Bitrate from kbps: `160 kbps` below 1 Mbps, else `2.4 Mbps` (one decimal), or `20 Mbps` with
 * `whole`.
 */
export function formatBitrate(kbps: number, opts: { whole?: boolean } = {}): string {
  if (!Number.isFinite(kbps) || kbps < 0) return '-';
  if (kbps < 1000) return `${Math.round(kbps)} kbps`;
  const mbps = kbps / 1000;
  return opts.whole ? `${Math.round(mbps)} Mbps` : `${mbps.toFixed(1)} Mbps`;
}

/** Percentage with one decimal: `6.0 %`; small values keep two (`0.12 %`). */
export function formatPercent(p: number): string {
  if (!Number.isFinite(p)) return '-';
  return p > 0 && p < 1 ? `${p.toFixed(2)} %` : `${p.toFixed(1)} %`;
}

/** Milliseconds with one decimal: `1.4 ms`. */
export function formatMs(ms: number): string {
  return Number.isFinite(ms) ? `${ms.toFixed(1)} ms` : '-';
}

/** Video mode as `1080p60`. */
export function formatVideoMode(height: number, fps: number): string {
  return `${height}p${Math.round(fps)}`;
}

/** Whole-second replay length as `30 s`. */
export function formatSeconds(seconds: number): string {
  return `${Math.round(seconds)} s`;
}

// Dates and times are local and in 24-hour form. English names are fixed (the UI is English).
const WEEKDAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
const MONTHS = [
  'January',
  'February',
  'March',
  'April',
  'May',
  'June',
  'July',
  'August',
  'September',
  'October',
  'November',
  'December',
];

/** Local midnight of the day of `ms`, as a day key. */
export function dayStart(ms: number): number {
  const d = new Date(ms);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}

/**
 * Day header of the library: `Today`, `Yesterday`, `Monday 14 December`, or with the year when it
 * is not the current one (`Monday 14 December 2025`).
 */
export function formatDayHeader(dayMs: number, nowMs: number = Date.now()): string {
  const today = dayStart(nowMs);
  const day = dayStart(dayMs);
  if (day === today) return 'Today';
  const y = new Date(today);
  y.setDate(y.getDate() - 1);
  if (day === y.getTime()) return 'Yesterday';
  const d = new Date(day);
  const base = `${WEEKDAYS[d.getDay()]} ${d.getDate()} ${MONTHS[d.getMonth()]}`;
  return d.getFullYear() === new Date(today).getFullYear() ? base : `${base} ${d.getFullYear()}`;
}

/** Local clock time `21:04`. */
export function formatClock(ms: number): string {
  const d = new Date(ms);
  return `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

/** Count with a noun: `1 clip`, `128 clips`, with thousands separated (`1,000 clips`). */
export function formatCount(n: number, singular: string, plural = `${singular}s`): string {
  return `${n.toLocaleString('en-US')} ${n === 1 ? singular : plural}`;
}

function unit(n: number, word: string): string {
  return `${n} ${word}${n === 1 ? '' : 's'}`;
}

/** Duration as words for assistive tech: `30 seconds`, `12 minutes 5 seconds`, `1 hour 2 minutes 3 seconds`. */
export function durationWords(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) seconds = 0;
  const total = Math.floor(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const parts: string[] = [];
  if (h > 0) parts.push(unit(h, 'hour'));
  if (m > 0) parts.push(unit(m, 'minute'));
  if (s > 0 || parts.length === 0) parts.push(unit(s, 'second'));
  return parts.join(' ');
}

/** Size as words for assistive tech, matching formatBytes: `76 megabytes`, `9.4 gigabytes`. */
export function bytesWords(bytes: number): string {
  const short = formatBytes(bytes);
  const words: Record<string, string> = { B: 'bytes', kB: 'kilobytes', MB: 'megabytes', GB: 'gigabytes', TB: 'terabytes' };
  const [value = '', u = ''] = short.split(' ');
  return words[u] ? `${value} ${words[u]}` : short;
}
