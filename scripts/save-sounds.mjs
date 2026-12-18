// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The source of the three save sounds (D-54): Glint, Bloop and Marimba.
//
//   node scripts/save-sounds.mjs
//       Writes crates/yoink-shell/sounds/glint.wav, bloop.wav and marimba.wav.
//   node scripts/save-sounds.mjs --check
//       Renders the sounds and compares them with those files. Exit code 1 on a difference.
//
// The recorder plays the WAV files as they are; this script is how they were made, and how to
// change one. Each sound is synthesized here from nothing (no samples, no recordings): struck
// and rung voices in a small room, rendered at 96 kHz, brought down to 48 kHz, set to one common
// loudness with a true-peak ceiling, and written as 16-bit stereo with triangular dither.
//
// Before a sound is changed, someone has to hear the result: build a few candidates, let the
// owner pick by ear, and only then replace the file (D-52, D-54).
//
// The files in the repository were made with Node 26. Another version of Node may round a sine
// or an exponential differently in the last bit, so --check is not part of the gate.
//
// Plain Node, no npm packages. It never touches the network and plays nothing.

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

/** Internal rate: everything is rendered here, so nothing aliases. */
const SR = 96000;
/** Rate of the files. */
const OUT_SR = 48000;
const TAU = 2 * Math.PI;

const db = (x) => 20 * Math.log10(Math.max(Math.abs(x), 1e-12));
const lin = (d) => 10 ** (d / 20);
/** Frequency of a MIDI note number (69 = A4 = 440 Hz). */
const midi = (m) => 440 * 2 ** ((m - 69) / 12);
/** Seconds to samples at the internal rate. */
const smp = (s) => Math.round(s * SR);

/** Seeded random numbers in [0, 1) (mulberry32). */
function rng(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

// ---------------------------------------------------------------------------------------------
// Excitations

/** A raised-cosine pulse `width` seconds long whose samples sum to 1 (a soft impact). */
function pulse(width) {
  const N = Math.max(2, smp(width));
  const x = new Float64Array(N);
  let s = 0;
  for (let i = 0; i < N; i++) {
    x[i] = 0.5 * (1 - Math.cos((TAU * (i + 0.5)) / N));
    s += x[i];
  }
  for (let i = 0; i < N; i++) x[i] /= s;
  return x;
}

/** White noise in [-1, 1], `dur` seconds. */
function white(dur, seed) {
  const r = rng(seed);
  const x = new Float64Array(smp(dur));
  for (let i = 0; i < x.length; i++) x[i] = 2 * r() - 1;
  return x;
}

/** Multiplies `x` in place by a raised-cosine attack followed by an exponential decay. */
function shape(x, { attack = 0.001, tau = 0.01, hold = 0 }) {
  const a = Math.max(1, smp(attack));
  const h = smp(hold);
  for (let i = 0; i < x.length; i++) {
    let e;
    if (i < a) e = 0.5 * (1 - Math.cos((Math.PI * i) / a));
    else if (i < a + h) e = 1;
    else e = Math.exp(-(i - a - h) / (tau * SR));
    x[i] *= e;
  }
  return x;
}

// ---------------------------------------------------------------------------------------------
// Filters

/** A biquad section (RBJ cookbook designs), transposed direct form II. */
class Biquad {
  constructor(b0, b1, b2, a0, a1, a2) {
    this.b0 = b0 / a0;
    this.b1 = b1 / a0;
    this.b2 = b2 / a0;
    this.a1 = a1 / a0;
    this.a2 = a2 / a0;
  }
  static lowpass(f, q = Math.SQRT1_2, sr = SR) {
    const w = (TAU * f) / sr, c = Math.cos(w), al = Math.sin(w) / (2 * q);
    return new Biquad((1 - c) / 2, 1 - c, (1 - c) / 2, 1 + al, -2 * c, 1 - al);
  }
  static highpass(f, q = Math.SQRT1_2, sr = SR) {
    const w = (TAU * f) / sr, c = Math.cos(w), al = Math.sin(w) / (2 * q);
    return new Biquad((1 + c) / 2, -(1 + c), (1 + c) / 2, 1 + al, -2 * c, 1 - al);
  }
  /** Filters `x` into a new array. */
  run(x) {
    const y = new Float64Array(x.length);
    let z1 = 0, z2 = 0;
    const { b0, b1, b2, a1, a2 } = this;
    for (let i = 0; i < x.length; i++) {
      const v = x[i];
      const o = b0 * v + z1;
      z1 = b1 * v - a1 * o + z2;
      z2 = b2 * v - a2 * o;
      y[i] = o;
    }
    return y;
  }
}

/** Runs `x` through several filters in series. */
const chain = (x, ...filters) => filters.reduce((y, f) => f.run(y), x);

// ---------------------------------------------------------------------------------------------
// Voices

/**
 * A bank of resonators (the modes of a struck object) driven by `exc`. Each mode is
 * `{ f, tau, a }`: frequency in Hz, decay time constant in seconds, amplitude. A mode whose
 * period is long next to the excitation rings at amplitude `a` per unit of excitation area.
 */
function resonate(exc, modes, dur) {
  const len = smp(dur);
  const y = new Float64Array(len);
  for (const m of modes) {
    if (m.f >= SR * 0.45) continue;
    const w = (TAU * m.f) / SR;
    const r = Math.exp(-1 / (m.tau * SR));
    const c1 = 2 * r * Math.cos(w), c2 = -r * r, g = m.a * Math.sin(w);
    let y1 = 0, y2 = 0;
    for (let i = 0; i < len; i++) {
      const v = (i < exc.length ? g * exc[i] : 0) + c1 * y1 + c2 * y2;
      y2 = y1;
      y1 = v;
      y[i] += v;
    }
  }
  return y;
}

/**
 * A sum of decaying sine partials. Each part is `{ f, a, tau, attack, phase, hold }`.
 * `bend(t)` multiplies every frequency (for a pitch that settles after the onset).
 */
function tone(dur, parts, bend) {
  const len = smp(dur);
  const y = new Float64Array(len);
  let warp = null;
  if (bend) {
    // Integral of the bend, so each partial's phase is f * warp[i].
    warp = new Float64Array(len);
    let acc = 0;
    for (let i = 0; i < len; i++) {
      warp[i] = acc;
      acc += bend(i / SR) / SR;
    }
  }
  for (const p of parts) {
    if (p.f >= SR * 0.45) continue;
    const att = Math.max(1, smp(p.attack ?? 0.002));
    const hold = smp(p.hold ?? 0);
    const ph = p.phase ?? 0;
    const k = 1 / (p.tau * SR);
    for (let i = 0; i < len; i++) {
      let e;
      if (i < att) e = 0.5 * (1 - Math.cos((Math.PI * i) / att));
      else if (i < att + hold) e = 1;
      else e = Math.exp(-(i - att - hold) * k);
      if (e < 1e-6 && i > att) break;
      const t = warp ? warp[i] : i / SR;
      y[i] += p.a * e * Math.sin(TAU * p.f * t + ph);
    }
  }
  return y;
}

/** Scales `x` in place so its largest sample is `peak`. */
function normalize(x, peak = 1) {
  let m = 0;
  for (let i = 0; i < x.length; i++) m = Math.max(m, Math.abs(x[i]));
  if (m > 0) for (let i = 0; i < x.length; i++) x[i] *= peak / m;
  return x;
}

/** Adds `b` into `a` (in place) from `at` seconds, times `gain`. */
function addInto(a, b, at = 0, gain = 1) {
  const o = smp(at);
  const end = Math.min(a.length, o + b.length);
  for (let i = Math.max(0, o); i < end; i++) a[i] += gain * b[i - o];
  return a;
}

/** A gentle saturator (keeps peaks round and adds a little harmonic warmth). */
function saturate(x, drive = 1.5) {
  const y = new Float64Array(x.length);
  for (let i = 0; i < x.length; i++) y[i] = Math.tanh(drive * x[i]) / drive;
  return y;
}

// ---------------------------------------------------------------------------------------------
// Stereo and space

/** A stereo buffer that voices are placed into. */
class Mix {
  constructor(dur) {
    this.L = new Float64Array(smp(dur));
    this.R = new Float64Array(smp(dur));
  }
  /** Adds a mono voice at `at` seconds; `pan` from -1 (left) to 1 (right), equal power. */
  add(x, { at = 0, gain = 1, pan = 0 } = {}) {
    const th = ((pan + 1) * Math.PI) / 4;
    // Equal power, scaled so the center is unity in each channel.
    addInto(this.L, x, at, gain * Math.cos(th) * Math.SQRT2);
    addInto(this.R, x, at, gain * Math.sin(th) * Math.SQRT2);
    return this;
  }
  /** Adds a stereo pair. */
  addStereo(s, { at = 0, gain = 1 } = {}) {
    addInto(this.L, s.L, at, gain);
    addInto(this.R, s.R, at, gain);
    return this;
  }
  /** Applies the same filter design to both channels. */
  filter(...filters) {
    this.L = chain(this.L, ...filters);
    this.R = chain(this.R, ...filters);
    return this;
  }
}

/** A few discrete early reflections (a small room). Returns the reflections only. */
function earlyReflections(src, taps) {
  const out = { L: new Float64Array(src.L.length), R: new Float64Array(src.R.length) };
  for (const t of taps) {
    const th = ((t.pan + 1) * Math.PI) / 4;
    const mono = new Float64Array(src.L.length);
    for (let i = 0; i < mono.length; i++) mono[i] = 0.5 * (src.L[i] + src.R[i]);
    const dull = Biquad.lowpass(t.lp ?? 7000, 0.6).run(mono);
    addInto(out.L, dull, t.time, lin(t.db) * Math.cos(th) * Math.SQRT2);
    addInto(out.R, dull, t.time, lin(t.db) * Math.sin(th) * Math.SQRT2);
  }
  return out;
}

/** A feedback echo with a darkening loop. Returns the repeats only (no direct sound). */
function echo(src, { time, feedback, lp = 3000, hp = 200, spread = 0 }) {
  const N = src.L.length;
  const out = { L: new Float64Array(N), R: new Float64Array(N) };
  const d = smp(time);
  const aL = 1 - Math.exp((-TAU * lp) / SR);
  const aH = 1 - Math.exp((-TAU * hp) / SR);
  for (const [ch, other] of [['L', 'R'], ['R', 'L']]) {
    const buf = new Float64Array(N);
    let l = 0, h = 0;
    for (let i = 0; i < N; i++) {
      const back = i >= d ? buf[i - d] : 0;
      // One-pole low-pass then high-pass in the loop: each repeat is duller and thinner.
      l += aL * (back - l);
      h += aH * (l - h);
      const fed = l - h;
      const dry = (1 - spread) * src[ch][i] + spread * src[other][i];
      buf[i] = dry + feedback * fed;
      out[ch][i] = i >= d ? buf[i - d] : 0;
    }
  }
  return out;
}

/** The first prime at or above `n`. */
function nearestPrime(n) {
  const isPrime = (k) => {
    if (k < 2) return false;
    for (let i = 2; i * i <= k; i++) if (k % i === 0) return false;
    return true;
  };
  let k = n;
  while (!isPrime(k)) k++;
  return k;
}

/**
 * Reverb: 4 diffusing all-passes per channel into a 16-line feedback delay network with a
 * Hadamard mixing matrix and a damping filter in every line, so high frequencies die sooner.
 * `t60` is the decay time at low frequencies, `t60hf` the decay time at `fhf` Hz.
 * Returns the reverberation only.
 */
function reverb(src, { t60, t60hf, fhf = 6000, size = 1, predelay = 0.012, lp = 8000, hp = 180 }) {
  const N = src.L.length;
  const diffuse = (x, lens) => {
    let y = x;
    for (const ms of lens) {
      const d = nearestPrime(smp((ms * size) / 1000));
      const g = 0.62;
      const o = new Float64Array(N);
      const buf = new Float64Array(N);
      for (let i = 0; i < N; i++) {
        const back = i >= d ? buf[i - d] : 0;
        const v = y[i] + g * back;
        buf[i] = v;
        o[i] = back - g * v;
      }
      y = o;
    }
    return y;
  };
  const pd = smp(predelay);
  const inL = diffuse(src.L, [4.31, 6.73, 9.17, 12.41]);
  const inR = diffuse(src.R, [4.77, 7.13, 9.71, 13.07]);

  const ms = [15.1, 17.9, 19.3, 22.7, 24.1, 26.9, 29.3, 31.7, 34.3, 36.7, 39.1, 42.3, 45.1, 47.9, 51.1, 54.7];
  const K = 16;
  const len = ms.map((m) => nearestPrime(smp((m * size) / 1000)));
  const lines = len.map((l) => new Float64Array(l));
  const pos = new Int32Array(K);
  const gain = new Float64Array(K), pole = new Float64Array(K), state = new Float64Array(K);
  const w = (TAU * fhf) / SR;
  for (let k = 0; k < K; k++) {
    gain[k] = 10 ** ((-3 * len[k]) / (SR * t60));
    // One-pole low-pass whose gain at fhf makes that frequency decay in t60hf.
    const G2 = (10 ** ((-3 * len[k]) / SR * (1 / t60hf - 1 / t60))) ** 2;
    const c = 1 - G2 * Math.cos(w);
    pole[k] = (c - Math.sqrt(c * c - (1 - G2) * (1 - G2))) / (1 - G2);
  }
  const outL = new Float64Array(N), outR = new Float64Array(N);
  const s = new Float64Array(K);
  // Output signs: two patterns that agree on half of the lines, so left and right are
  // decorrelated.
  const sgnL = [1, -1, 1, 1, -1, 1, -1, -1, 1, 1, -1, 1, -1, -1, 1, -1];
  const sgnR = [1, -1, 1, 1, 1, -1, -1, 1, -1, 1, 1, -1, -1, 1, -1, -1];
  for (let i = 0; i < N; i++) {
    const xl = i >= pd ? inL[i - pd] : 0;
    const xr = i >= pd ? inR[i - pd] : 0;
    let ol = 0, or = 0;
    for (let k = 0; k < K; k++) {
      const o = lines[k][pos[k]];
      ol += sgnL[k] * o;
      or += sgnR[k] * o;
      state[k] = (1 - pole[k]) * o + pole[k] * state[k];
      s[k] = gain[k] * state[k];
    }
    // Fast Walsh-Hadamard transform, scaled to be orthonormal (1/4 for 16 lines).
    for (let h = 1; h < K; h <<= 1) {
      for (let a = 0; a < K; a += h << 1) {
        for (let b = a; b < a + h; b++) {
          const u = s[b], v = s[b + h];
          s[b] = u + v;
          s[b + h] = u - v;
        }
      }
    }
    for (let k = 0; k < K; k++) {
      lines[k][pos[k]] = (k & 1 ? xr : xl) * 0.5 + s[k] * 0.25;
      pos[k] = pos[k] + 1 === len[k] ? 0 : pos[k] + 1;
    }
    outL[i] = ol * 0.25;
    outR[i] = or * 0.25;
  }
  const post = [Biquad.highpass(hp), Biquad.lowpass(lp, 0.6)];
  return { L: chain(outL, ...post), R: chain(outR, ...post) };
}

/** Total energy of a stereo pair. */
function energy(s) {
  let e = 0;
  for (let i = 0; i < s.L.length; i++) e += s.L[i] * s.L[i] + s.R[i] * s.R[i];
  return e;
}

/** Adds `wet` to `mix` so that its energy sits `below` dB under the energy of `dry`. */
function addWet(mix, dry, wet, below) {
  const g = Math.sqrt(energy(dry) / Math.max(energy(wet), 1e-20)) * lin(-below);
  mix.addStereo(wet, { gain: g });
}

/** Reflections of a small, soft room. */
const ROOM = [
  { time: 0.0071, db: -8, pan: -0.6, lp: 6000 },
  { time: 0.0113, db: -10, pan: 0.5, lp: 5000 },
  { time: 0.0173, db: -13, pan: -0.3, lp: 4200 },
  { time: 0.0231, db: -15, pan: 0.7, lp: 3600 },
  { time: 0.0317, db: -18, pan: -0.8, lp: 3000 },
];

// ---------------------------------------------------------------------------------------------
// Instruments

/**
 * A marimba bar under a soft mallet: the fundamental, a partial two octaves up that fades fast,
 * a trace of the one above it, and the mallet's felt thud.
 */
function marimbaNote(f, seed) {
  const tau = 0.125 * (523.25 / f) ** 0.5;
  const y = tone(1.2, [
    { f, a: 1, tau, attack: 0.003 },
    { f: 4 * f, a: 0.1, tau: 0.026, attack: 0.0015 },
    { f: 10 * f, a: 0.022, tau: 0.007, attack: 0.001 },
  ]);
  const thud = chain(
    shape(white(0.06, seed), { attack: 0.001, tau: 0.006 }),
    Biquad.lowpass(650, 0.7), Biquad.highpass(120),
  );
  addInto(y, normalize(thud, 0.12), 0, 1);
  return y;
}

/** A round, soft synth note that scoops up into its pitch; `under` adds the octave below. */
function bloopNote(f, under) {
  const bend = (t) => 2 ** ((-45 / 1200) * Math.exp(-t / 0.016));
  return tone(0.9, [
    { f, a: 1, tau: 0.085, attack: 0.007, hold: 0.012 },
    { f: 2 * f, a: 0.15, tau: 0.055, attack: 0.007 },
    { f: 3 * f, a: 0.045, tau: 0.035, attack: 0.007 },
    ...(under ? [{ f: f / 2, a: 0.22, tau: 0.07, attack: 0.012 }] : []),
  ], bend);
}

/**
 * A small hard object clicking shut: a short impact driving a few body resonances near 1 kHz
 * and a crowd of brief high ones.
 */
function click({ seed, bright = 1, body = 1 }) {
  const r = rng(seed);
  const exc = new Float64Array(smp(0.012));
  addInto(exc, pulse(0.00035), 0, 1);
  const scrape = chain(shape(white(0.01, seed + 1), { attack: 0.0002, tau: 0.0009 }), Biquad.highpass(1800));
  addInto(exc, scrape, 0, 0.05 * bright);
  const modes = [
    { f: 380, tau: 0.012 * body, a: 0.3 },
    { f: 610, tau: 0.011 * body, a: 0.4 },
    { f: 905, tau: 0.009 * body, a: 0.45 },
    { f: 1180, tau: 0.01 * body, a: 0.85 },
    { f: 1265, tau: 0.009 * body, a: 0.6 },
    { f: 1730, tau: 0.006 * body, a: 0.35 },
  ];
  for (let i = 0; i < 22; i++) {
    const f = 2000 * 4.5 ** r();
    modes.push({ f, tau: 0.0032 * (2000 / f) ** 0.9, a: 0.3 * bright * (2000 / f) ** 0.5 * (0.5 + r()) });
  }
  // Sound leaves a struck object as its surface accelerates, so there is no steady push in it.
  // Round off the very first instant (under a millisecond), as a mastering limiter would, so the
  // click's level is set by its body and not by one sample.
  return normalize(saturate(normalize(Biquad.highpass(300).run(resonate(exc, modes, 0.2))), 1.6));
}

/** A small clear bell note (celesta-like: harmonic, so two of them never clash). */
function bellNote(f) {
  const bend = (t) => 1 + 0.002 * Math.exp(-t / 0.008);
  return tone(1.2, [
    { f, a: 1, tau: 0.09, attack: 0.001 },
    { f: f + 0.9, a: 0.08, tau: 0.09, attack: 0.001, phase: 0.7 },
    { f: 2 * f, a: 0.1, tau: 0.05, attack: 0.001 },
    { f: 3 * f, a: 0.035, tau: 0.03, attack: 0.001 },
    { f: 4 * f, a: 0.03, tau: 0.02, attack: 0.0008 },
  ], bend);
}

// ---------------------------------------------------------------------------------------------
// The sounds. Each returns a stereo Mix at the internal rate.

/** Glint: a light click, then two small bell notes a fifth apart (A5, E6) with a short trail. */
function glint() {
  const dry = new Mix(1.6);
  const tick = new Mix(1.6).add(click({ seed: 51, bright: 1.2, body: 1.2 }), { at: 0, gain: 1.1, pan: -0.15 });
  const bells = new Mix(1.6);
  bells.add(bellNote(midi(81)), { at: 0.085, gain: 0.8, pan: -0.15 }); // A5
  bells.add(bellNote(midi(88)), { at: 0.185, gain: 1.0, pan: 0.2 }); // E6
  dry.addStereo(tick).addStereo(bells);
  dry.addStereo(echo(bells, { time: 0.11, feedback: 0.3, lp: 3500, hp: 300, spread: 0.6 }), { gain: lin(-9) });
  const mix = new Mix(1.6).addStereo(dry);
  mix.addStereo(earlyReflections(tick, ROOM), { gain: 0.7 });
  addWet(mix, dry, reverb(dry, { t60: 0.8, t60hf: 0.38, predelay: 0.015 }), 12);
  return mix;
}

/** Bloop: two round synth notes a sixth apart (G4, E5). */
function bloop() {
  const voices = new Mix(1.2);
  const cents = (c) => 2 ** (c / 1200);
  for (const [m, at, gain, pan] of [[67, 0, 0.9, -0.12], [76, 0.135, 1.0, 0.12]]) {
    // Each note twice, the second copy a few cents sharp, quieter and on the other side.
    voices.add(bloopNote(midi(m), at === 0), { at, gain, pan });
    voices.add(bloopNote(midi(m) * cents(6), at === 0), { at, gain: gain * lin(-10), pan: -pan * 3 });
  }
  // Level the bus so the saturator works in its gentle range.
  let peak = 0;
  for (let i = 0; i < voices.L.length; i++) peak = Math.max(peak, Math.abs(voices.L[i]), Math.abs(voices.R[i]));
  const dry = new Mix(1.2);
  for (const ch of ['L', 'R']) {
    const lev = Float64Array.from(voices[ch], (v) => (v / peak) * 0.8);
    dry[ch] = saturate(lev, 1.2);
  }
  dry.filter(Biquad.lowpass(5000, 0.6));
  const mix = new Mix(1.2).addStereo(dry);
  addWet(mix, dry, reverb(dry, { t60: 0.55, t60hf: 0.25, predelay: 0.01, lp: 5000 }), 13);
  return mix;
}

/** Marimba: three soft-mallet notes rolling up a major chord (G4, C5, E5), low and warm. */
function marimba() {
  const dry = new Mix(1.5);
  dry.add(marimbaNote(midi(67), 41), { at: 0, gain: 0.8, pan: -0.25 }); // G4
  dry.add(marimbaNote(midi(72), 42), { at: 0.078, gain: 0.9, pan: 0.0 }); // C5
  dry.add(marimbaNote(midi(76), 43), { at: 0.156, gain: 1.0, pan: 0.25 }); // E5
  const mix = new Mix(1.5).addStereo(dry);
  addWet(mix, dry, reverb(dry, { t60: 0.8, t60hf: 0.35, predelay: 0.012 }), 12);
  return mix;
}

// ---------------------------------------------------------------------------------------------
// Mastering (at the output rate)

function kaiserSinc(taps, cutoff, beta) {
  const besselI0 = (x) => {
    let s = 1, t = 1;
    for (let k = 1; k < 40; k++) {
      t *= (x / (2 * k)) ** 2;
      s += t;
    }
    return s;
  };
  const h = new Float64Array(taps);
  const M = (taps - 1) / 2;
  let sum = 0;
  for (let i = 0; i < taps; i++) {
    const k = i - M;
    const sinc = k === 0 ? 2 * cutoff : Math.sin(TAU * cutoff * k) / (Math.PI * k);
    const wnd = besselI0(beta * Math.sqrt(1 - (k / M) ** 2)) / besselI0(beta);
    h[i] = sinc * wnd;
    sum += h[i];
  }
  for (let i = 0; i < taps; i++) h[i] /= sum;
  return h;
}

/** 96 kHz to 48 kHz: a linear-phase low-pass (about -100 dB above 26 kHz), then every other sample. */
function decimate2(x) {
  const h = kaiserSinc(191, 0.2292, 10); // cutoff 22 kHz at 96 kHz
  const M = (h.length - 1) / 2;
  const y = new Float64Array(Math.floor(x.length / 2));
  for (let j = 0; j < y.length; j++) {
    const c = 2 * j;
    let s = 0;
    for (let k = 0; k < h.length; k++) {
      const i = c + k - M;
      if (i >= 0 && i < x.length) s += h[k] * x[i];
    }
    y[j] = s;
  }
  return y;
}

/** K-weighting (ITU-R BS.1770) at 48 kHz. */
function kWeight(x) {
  const shelf = new Biquad(1.53512485958697, -2.69169618940638, 1.19839281085285, 1, -1.69065929318241, 0.73248077421585);
  const hp = new Biquad(1, -2, 1, 1, -1.99004745483398, 0.99007225036621);
  return hp.run(shelf.run(x));
}

/**
 * Loudness of a short stereo sound in LUFS-like units: K-weighted power smoothed with a 125 ms
 * time constant (a sound level meter's "fast"), at its maximum.
 */
function loudness(L, R) {
  const kl = kWeight(L), kr = kWeight(R);
  const a = 1 - Math.exp(-1 / (0.125 * OUT_SR));
  let e = 0, fast = 0;
  for (let i = 0; i < kl.length; i++) {
    e += a * (kl[i] * kl[i] + kr[i] * kr[i] - e);
    fast = Math.max(fast, e);
  }
  return -0.691 + 10 * Math.log10(Math.max(fast, 1e-12));
}

/** Largest value between the samples as well as on them (4x oversampled), in dBFS. */
function truePeakDb(x) {
  const h = kaiserSinc(127, 0.125 * 0.9, 9);
  const M = (h.length - 1) / 2;
  let peak = 0;
  for (let j = 0; j < x.length * 4; j++) {
    let s = 0;
    // The zero-stuffed input has a sample at every 4th position.
    for (let k = (4 - ((j - M) % 4 + 4) % 4) % 4; k < h.length; k += 4) {
      const i = (j + k - M) / 4;
      if (i >= 0 && i < x.length) s += h[k] * x[i];
    }
    peak = Math.max(peak, Math.abs(s * 4));
  }
  return db(peak);
}

/**
 * Loudness of every sound, on the meter above. It is 2 units under the two-note chime that was
 * the save sound before these (D-52), which read -13.03.
 */
const TARGET_LOUDNESS = -15.02886295810408;
/** No true peak above this, dBTP. */
const CEILING = -1;
/** Silence before the sound, so a waking audio device cannot swallow the attack. */
const LEAD_S = 0.005;

/** A 96 kHz mix as a trimmed, faded 48 kHz pair (not yet leveled). */
function finish(mix) {
  const hp = Biquad.highpass(45);
  let L = decimate2(hp.run(mix.L)), R = decimate2(hp.run(mix.R));
  let peak = 0;
  for (let i = 0; i < L.length; i++) peak = Math.max(peak, Math.abs(L[i]), Math.abs(R[i]));
  // The end: 50 ms after the tail falls 60 dB under the peak, with the last 80 ms faded to zero.
  let last = 0;
  for (let i = 0; i < L.length; i++) if (Math.max(Math.abs(L[i]), Math.abs(R[i])) > peak * lin(-60)) last = i;
  const end = Math.min(L.length, last + Math.round(0.05 * OUT_SR));
  const fade = Math.min(end, Math.round(0.08 * OUT_SR));
  L = L.slice(0, end);
  R = R.slice(0, end);
  for (let i = 0; i < fade; i++) {
    const g = 0.5 * (1 + Math.cos((Math.PI * i) / (fade - 1)));
    L[end - fade + i] *= g;
    R[end - fade + i] *= g;
  }
  return { L, R };
}

/** `s` at the target loudness, or lower when its true peak would pass the ceiling. */
function level(s) {
  let g = lin(TARGET_LOUDNESS - loudness(s.L, s.R));
  const scaled = () => ({ L: Float64Array.from(s.L, (v) => v * g), R: Float64Array.from(s.R, (v) => v * g) });
  let o = scaled();
  const tp = Math.max(truePeakDb(o.L), truePeakDb(o.R));
  if (tp > CEILING) {
    g *= lin(CEILING - tp);
    o = scaled();
  }
  return o;
}

function withLead(s) {
  const n = Math.round(LEAD_S * OUT_SR);
  const L = new Float64Array(s.L.length + n), R = new Float64Array(s.R.length + n);
  L.set(s.L, n);
  R.set(s.R, n);
  return { L, R };
}

/** A complete WAV file (PCM, 48 kHz, stereo, 16 bit) with triangular dither. */
function wav16(L, R, seed) {
  const r = rng(seed);
  const N = L.length;
  const out = Buffer.alloc(44 + N * 4);
  out.write('RIFF', 0);
  out.writeUInt32LE(36 + N * 4, 4);
  out.write('WAVEfmt ', 8);
  out.writeUInt32LE(16, 16);
  out.writeUInt16LE(1, 20);
  out.writeUInt16LE(2, 22);
  out.writeUInt32LE(OUT_SR, 24);
  out.writeUInt32LE(OUT_SR * 4, 28);
  out.writeUInt16LE(4, 32);
  out.writeUInt16LE(16, 34);
  out.write('data', 36);
  out.writeUInt32LE(N * 4, 40);
  const q = (v, silent) => {
    // No dither on exact silence, so the lead-in and the last sample stay at zero.
    const d = silent ? 0 : r() - r();
    return Math.max(-32768, Math.min(32767, Math.round(v * 32767 + d)));
  };
  for (let i = 0; i < N; i++) {
    const silent = L[i] === 0 && R[i] === 0;
    out.writeInt16LE(q(L[i], silent), 44 + i * 4);
    out.writeInt16LE(q(R[i], silent), 46 + i * 4);
  }
  return out;
}

// ---------------------------------------------------------------------------------------------

/** The sounds, with the seed of each one's dither. */
const SOUNDS = [
  { file: 'glint.wav', build: glint, dither: 105 },
  { file: 'bloop.wav', build: bloop, dither: 104 },
  { file: 'marimba.wav', build: marimba, dither: 103 },
];

const check = process.argv.includes('--check');
const unknown = process.argv.slice(2).filter((a) => a !== '--check');
if (unknown.length) {
  console.error(`save-sounds: unknown argument ${unknown[0]}`);
  process.exit(1);
}

const dir = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'crates', 'yoink-shell', 'sounds');
let different = 0;
for (const s of SOUNDS) {
  const pair = withLead(level(finish(s.build())));
  const wav = wav16(pair.L, pair.R, s.dither);
  const file = path.join(dir, s.file);
  const seconds = (pair.L.length / OUT_SR).toFixed(3);
  if (check) {
    const same = fs.existsSync(file) && fs.readFileSync(file).equals(wav);
    if (!same) different++;
    console.log(`${s.file}: ${seconds} s, ${wav.length} bytes, ${same ? 'same as the file' : 'DIFFERENT from the file'}`);
  } else {
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(file, wav);
    console.log(`${s.file}: ${seconds} s, ${wav.length} bytes, written`);
  }
}
if (different) {
  console.error(`save-sounds: ${different} of ${SOUNDS.length} files differ from what this script renders`);
  process.exit(1);
}
