// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The editor's preview (architecture 14.1). Plain TypeScript with no framework state: the muted
// <video> is the master clock, each audio track plays in its own <audio> element routed through
// Web Audio (`source -> track gain -> master gain -> limiter -> destination`, an analyser per
// track and two on the master for the meters), and a requestVideoFrameCallback loop keeps the
// audio in step and reports the time and levels for the page to write straight to the DOM.
//
// Starting the sound. After play() and after a seek during playback the video's clock runs for
// a moment, stands still for some tens of milliseconds while its pipeline starts, and only then
// runs for good. An audio element started at once does not stand still: it gets ahead by that
// much, and the hard resync then pulls it back, which is heard as a short stretch played twice.
// So the audio is held (paused at the video's time) through that start and begins once the
// clock has run without a break for STEADY_MS, at the time the video has then.

/** dB at or below this is silence (the gain slider's bottom). */
export const SILENT_DB = -60;
/** Audio further than this from the video is hard-resynced (s). */
const RESYNC_S = 0.04;
/** The held audio starts once the video's clock has run without a break for this long (ms).
 *  Longer than the short run before the clock stands still (20 ms measured). */
const STEADY_MS = 40;
/** How often the held audio looks at the video's clock (ms). */
const HOLD_POLL_MS = 8;
/** The clock counts as having moved between two looks beyond this (s). */
const CLOCK_MOVED_S = 0.001;
/** Gain changes glide with this time constant (s), so they do not click. */
const GAIN_TIME_CONSTANT_S = 0.01;
/** The limiter counts as reducing gain beyond this (dB). */
const LIMITER_ACTIVE_DB = -0.5;
/** All-zero output for this long while sound is expected switches to the fallback (ms). */
const WATCHDOG_MS = 2000;
/** A peak bucket above this (of 32767, about -50 dBFS) means the track should be heard. */
const EXPECT_SIGNAL_PEAK = 100;
/** Analyser window, samples. */
const ANALYSER_SIZE = 1024;

export interface EngineTrack {
  /** Audio track index in the clip. */
  index: number;
  /** URL of the track's own audio file; null when it has none (empty track, no FFmpeg). */
  url: string | null;
}

/** Levels in dBFS (-Infinity for silence); one object, reused for every frame. */
export interface EngineLevels {
  /** By position in the track list given to the engine. */
  tracks: number[];
  left: number;
  right: number;
}

export interface EngineCallbacks {
  /** Every presented frame while playing, and after each seek: time and levels. */
  frame?(t: number, levels: EngineLevels | null): void;
  playing?(playing: boolean): void;
  /** Playback stopped at the out point or at the end of the clip. */
  ended?(): void;
  /** Web Audio produced silence while sound was expected; volume-only playback from now on. */
  fallback?(): void;
  limiter?(active: boolean): void;
  /** `which`: `video` or the audio track index. */
  mediaError?(which: 'video' | number, message: string): void;
  /** loadedmetadata / error of every media element, for the UI log. */
  media?(event: 'loadedmetadata' | 'error', which: 'video' | number, detail: string): void;
}

interface Lane {
  index: number;
  url: string | null;
  el: HTMLAudioElement | null;
  gain: GainNode | null;
  analyser: AnalyserNode | null;
  gainDb: number;
  audible: boolean;
  peaks: { values: number[]; perSecond: number } | null;
}

/** Sync statistics, for checks from the console. */
export interface EngineStats {
  resyncs: number;
  /** Largest |audio - video| seen at a frame callback, ms. */
  maxDriftMs: number;
  /** Largest |audio - video| over the last frame callback, ms. */
  driftMs: number;
  frames: number;
}

function linear(db: number): number {
  return db <= SILENT_DB ? 0 : 10 ** (db / 20);
}

function peakDb(buf: Float32Array<ArrayBuffer>, analyser: AnalyserNode): number {
  analyser.getFloatTimeDomainData(buf);
  let m = 0;
  for (let i = 0; i < buf.length; i++) {
    const v = Math.abs(buf[i] ?? 0);
    if (v > m) m = v;
  }
  return m > 0 ? 20 * Math.log10(m) : -Infinity;
}

export class PreviewEngine {
  readonly stats: EngineStats = { resyncs: 0, maxDriftMs: 0, driftMs: 0, frames: 0 };
  /** The limiter, exposed for checks (its threshold can be lowered from the dev console). */
  readonly limiter: DynamicsCompressorNode | null = null;

  private readonly video: HTMLVideoElement;
  private readonly fps: number;
  private readonly cb: EngineCallbacks;
  private readonly lanes: Lane[];
  private ctx: AudioContext | null = null;
  private master: GainNode | null = null;
  private left: AnalyserNode | null = null;
  private right: AnalyserNode | null = null;
  private buf = new Float32Array(ANALYSER_SIZE);
  private levels: EngineLevels;
  private inS = 0;
  private outS: number;
  private loop = false;
  private frameHandle = 0;
  private limiting = false;
  private usingFallback = false;
  private silentSince = 0;
  private destroyed = false;
  private lastSeekFrame: number | null = null;
  private pendingSeekFrame: number | null = null;
  /** The timer that watches the video's clock while the audio is held; 0 when it is not held. */
  private holdTimer = 0;
  /** The clock and the wall time at the last look, and when the clock's present run began (0
   *  while it stands still). */
  private heldAt = 0;
  private heldWall = 0;
  private runSince = 0;
  private readonly off: (() => void)[] = [];

  constructor(video: HTMLVideoElement, opts: { fps: number; duration: number; tracks: EngineTrack[] }, cb: EngineCallbacks) {
    this.video = video;
    this.fps = opts.fps > 0 ? opts.fps : 60;
    this.outS = opts.duration;
    this.cb = cb;
    this.levels = { tracks: opts.tracks.map(() => -Infinity), left: -Infinity, right: -Infinity };
    this.lanes = opts.tracks.map((t) => ({
      index: t.index,
      url: t.url,
      el: null,
      gain: null,
      analyser: null,
      gainDb: 0,
      audible: true,
      peaks: null,
    }));

    video.muted = true;
    video.playsInline = true;
    this.listen(video, 'play', () => {
      this.holdAudio();
      this.cb.playing?.(true);
      this.requestFrame();
    });
    this.listen(video, 'pause', () => {
      this.endHold();
      for (const l of this.lanes) l.el?.pause();
      this.alignAudio();
      this.cb.playing?.(false);
      this.silentSince = 0;
      this.levels.left = this.levels.right = -Infinity;
      this.levels.tracks.fill(-Infinity);
      this.cb.frame?.(this.video.currentTime, this.levels);
    });
    this.listen(video, 'seeking', () => {
      if (!this.video.paused) this.holdAudio();
      this.cb.frame?.(this.video.currentTime, null);
    });
    this.listen(video, 'seeked', () => {
      const pending = this.pendingSeekFrame;
      if (pending !== null && pending !== this.lastSeekFrame) {
        this.pendingSeekFrame = null;
        this.commitSeek(pending);
        return;
      }
      this.pendingSeekFrame = null;
      this.cb.frame?.(this.video.currentTime, null);
    });
    this.listen(video, 'ratechange', () => this.alignAudio());
    this.listen(video, 'ended', () => this.cb.ended?.());
    this.listen(video, 'loadedmetadata', () => {
      this.cb.media?.('loadedmetadata', 'video', `${video.videoWidth}x${video.videoHeight} ${video.duration.toFixed(3)} s`);
      this.cb.frame?.(this.video.currentTime, null);
    });
    this.listen(video, 'error', () => {
      const msg = video.error?.message || `media error ${video.error?.code ?? '?'}`;
      this.cb.media?.('error', 'video', msg);
      this.cb.mediaError?.('video', msg);
    });

    if (this.lanes.some((l) => l.url !== null)) {
      const ctx = new AudioContext({ latencyHint: 'playback' });
      this.ctx = ctx;
      const master = ctx.createGain();
      const limiter = ctx.createDynamicsCompressor();
      limiter.threshold.value = -1;
      limiter.knee.value = 0;
      limiter.ratio.value = 20;
      limiter.attack.value = 0.003;
      limiter.release.value = 0.1;
      const split = ctx.createChannelSplitter(2);
      this.left = this.analyser(ctx);
      this.right = this.analyser(ctx);
      master.connect(limiter);
      limiter.connect(ctx.destination);
      limiter.connect(split);
      split.connect(this.left, 0);
      split.connect(this.right, 1);
      this.master = master;
      (this as { limiter: DynamicsCompressorNode | null }).limiter = limiter;
      for (const lane of this.lanes) {
        if (lane.url === null) continue;
        const el = this.audioElement(lane, true);
        const source = ctx.createMediaElementSource(el);
        lane.gain = ctx.createGain();
        lane.analyser = this.analyser(ctx);
        source.connect(lane.gain);
        lane.gain.connect(master);
        lane.gain.connect(lane.analyser);
      }
    }
  }

  get currentTime(): number {
    return this.video.currentTime;
  }

  get paused(): boolean {
    return this.video.paused;
  }

  /** The last frame's index (frames start at 0). */
  get lastFrame(): number {
    const d = Number.isFinite(this.video.duration) && this.video.duration > 0 ? this.video.duration : this.outS;
    return Math.max(0, Math.ceil(d * this.fps - 1e-6) - 1);
  }

  /** Index of the frame on screen. */
  get frame(): number {
    return Math.max(0, Math.min(this.lastFrame, Math.floor(this.video.currentTime * this.fps + 1e-6)));
  }

  /** Starts playback inside the range (from the in point when the playhead is outside it). */
  play(): void {
    if (this.destroyed) return;
    if (this.pendingSeekFrame !== null) {
      const pending = this.pendingSeekFrame;
      this.pendingSeekFrame = null;
      this.commitSeek(pending);
    }
    this.lastSeekFrame = null;
    void this.ctx?.resume();
    const t = this.video.currentTime;
    if (t < this.inS - 0.5 / this.fps || t >= this.outS - 0.5 / this.fps) this.seek(this.inS);
    this.video.play().catch((e: unknown) => {
      if (!(e instanceof DOMException && e.name === 'AbortError')) {
        this.cb.mediaError?.('video', e instanceof Error ? e.message : String(e));
      }
    });
  }

  pause(): void {
    this.lastSeekFrame = null;
    this.video.pause();
  }

  toggle(): void {
    if (this.video.paused) this.play();
    else this.pause();
  }

  /** Shows the frame at `t` (seconds), frame-accurately. Coalesces rapid scrub/trim seeks so
   *  the decoder is not stalled by queued seeks faster than keyframe decode. */
  seek(t: number): void {
    const frame = Math.max(0, Math.min(this.lastFrame, Math.round(t * this.fps)));
    if (this.video.paused && this.lastSeekFrame === frame && this.pendingSeekFrame === null) {
      return;
    }
    if (this.video.seeking) {
      this.pendingSeekFrame = frame;
      this.cb.frame?.(frame / this.fps, null);
      return;
    }
    this.pendingSeekFrame = null;
    this.commitSeek(frame);
  }

  private commitSeek(frame: number): void {
    this.lastSeekFrame = frame;
    this.video.currentTime = frame / this.fps + 0.25 / this.fps;
    // When paused (scrubbing / trim dragging), skip seeking the 3 audio elements on every move;
    // the `play` handler aligns all audio tracks before playback starts. While playing, the
    // audio waits at the new place until the video runs there.
    if (!this.video.paused) this.holdAudio();
  }

  /** Moves `frames` frames from the one on screen (pauses first). */
  step(frames: number): void {
    if (!this.video.paused) this.video.pause();
    const target = Math.max(0, Math.min(this.lastFrame, this.frame + frames));
    this.seek(target / this.fps);
  }

  setTrack(index: number, opts: { gainDb: number; audible: boolean }): void {
    const lane = this.lanes.find((l) => l.index === index);
    if (!lane) return;
    lane.gainDb = opts.gainDb;
    lane.audible = opts.audible;
    const g = opts.audible ? linear(opts.gainDb) : 0;
    if (this.usingFallback) {
      if (lane.el) lane.el.volume = Math.min(1, g);
    } else if (lane.gain && this.ctx) {
      lane.gain.gain.setTargetAtTime(g, this.ctx.currentTime, GAIN_TIME_CONSTANT_S);
    }
  }

  /** Peaks of a track, so the watchdog knows when sound is expected. */
  setPeaks(index: number, values: number[], perSecond: number): void {
    const lane = this.lanes.find((l) => l.index === index);
    if (lane) lane.peaks = values.length > 0 ? { values, perSecond } : null;
  }

  /** The playable range; playback loops it with `loop`, else stops at `outS`. */
  setRange(inS: number, outS: number, loop: boolean): void {
    this.inS = inS;
    this.outS = outS;
    this.loop = loop;
  }

  get fallbackActive(): boolean {
    return this.usingFallback;
  }

  /** Switches to volume-only playback (also used by the watchdog). */
  useFallback(): void {
    if (this.usingFallback || this.destroyed) return;
    this.usingFallback = true;
    // A media element routed into Web Audio cannot leave it: new elements play directly.
    for (const lane of this.lanes) {
      if (!lane.el) continue;
      lane.el.pause();
      lane.el.removeAttribute('src');
      lane.el.load();
      lane.gain?.disconnect();
      const el = this.audioElement(lane, false);
      el.volume = Math.min(1, lane.audible ? linear(lane.gainDb) : 0);
    }
    void this.ctx?.close();
    this.ctx = null;
    this.left = this.right = null;
    this.levels.left = this.levels.right = -Infinity;
    this.levels.tracks.fill(-Infinity);
    if (this.video.paused) this.alignAudio();
    else this.holdAudio();
    if (this.limiting) {
      this.limiting = false;
      this.cb.limiter?.(false);
    }
    this.cb.fallback?.();
  }

  destroy(): void {
    if (this.destroyed) return;
    this.destroyed = true;
    if (this.frameHandle !== 0) this.video.cancelVideoFrameCallback(this.frameHandle);
    this.frameHandle = 0;
    this.endHold();
    this.video.pause();
    for (const f of this.off) f();
    for (const lane of this.lanes) {
      if (!lane.el) continue;
      lane.el.pause();
      lane.el.removeAttribute('src');
      lane.el.load();
      lane.el = null;
    }
    void this.ctx?.close();
    this.ctx = null;
  }

  // -------------------------------------------------------------------------------------------

  private listen<K extends keyof HTMLMediaElementEventMap>(
    el: HTMLMediaElement,
    type: K,
    fn: (e: HTMLMediaElementEventMap[K]) => void,
  ): void {
    el.addEventListener(type, fn);
    this.off.push(() => el.removeEventListener(type, fn));
  }

  private analyser(ctx: AudioContext): AnalyserNode {
    const a = ctx.createAnalyser();
    a.fftSize = ANALYSER_SIZE;
    a.smoothingTimeConstant = 0;
    return a;
  }

  private audioElement(lane: Lane, routed: boolean): HTMLAudioElement {
    const el = new Audio();
    // Before src: without it a routed element is silent (tainted) with no error.
    if (routed) el.crossOrigin = 'anonymous';
    el.preload = 'auto';
    const which = lane.index;
    this.listen(el, 'loadedmetadata', () => this.cb.media?.('loadedmetadata', which, `${el.duration.toFixed(3)} s`));
    this.listen(el, 'error', () => {
      const msg = el.error?.message || `media error ${el.error?.code ?? '?'}`;
      this.cb.media?.('error', which, msg);
      this.cb.mediaError?.(which, msg);
    });
    el.src = lane.url ?? '';
    lane.el = el;
    return el;
  }

  private alignAudio(): void {
    const t = this.video.currentTime;
    for (const l of this.lanes) {
      if (l.el && l.el.readyState > 0 && Math.abs(l.el.currentTime - t) > 0.001) l.el.currentTime = t;
    }
  }

  /** Holds the audio at the video's time until the video's clock runs for good (see the top). */
  private holdAudio(): void {
    for (const l of this.lanes) l.el?.pause();
    this.alignAudio();
    this.runSince = 0;
    this.heldAt = this.video.currentTime;
    this.heldWall = performance.now();
    if (this.holdTimer === 0) this.holdTimer = window.setInterval(this.watchClock, HOLD_POLL_MS);
  }

  private endHold(): void {
    if (this.holdTimer === 0) return;
    window.clearInterval(this.holdTimer);
    this.holdTimer = 0;
  }

  private watchClock = (): void => {
    const now = performance.now();
    const t = this.video.currentTime;
    const ran = !this.video.seeking && !this.video.paused && t > this.heldAt + CLOCK_MOVED_S;
    // A run began at the look before this one.
    if (!ran) this.runSince = 0;
    else if (this.runSince === 0) this.runSince = this.heldWall;
    this.heldAt = t;
    this.heldWall = now;
    if (this.runSince === 0 || now - this.runSince < STEADY_MS) return;
    this.endHold();
    this.alignAudio();
    this.playAudio();
  };

  private playAudio(): void {
    for (const l of this.lanes) {
      l.el?.play().catch(() => {
        // A pause or seek interrupted it; the next play retries.
      });
    }
  }

  private requestFrame(): void {
    if (this.frameHandle !== 0 || this.destroyed) return;
    this.frameHandle = this.video.requestVideoFrameCallback(this.onFrame);
  }

  private onFrame = (now: DOMHighResTimeStamp): void => {
    this.frameHandle = 0;
    if (this.destroyed) return;
    const t = this.video.currentTime;
    this.stats.frames++;

    // The range end: loop back or stop at the out point.
    if (!this.video.paused && t >= this.outS - 0.5 / this.fps) {
      if (this.loop) {
        this.seek(this.inS);
      } else {
        this.video.pause();
        this.seek(this.outS);
        this.cb.ended?.();
        return;
      }
    }

    // Sync. Held audio is waiting for the video on purpose.
    let drift = 0;
    for (const l of this.lanes) {
      const el = l.el;
      if (!el || el.readyState < 2 || this.holdTimer !== 0) continue;
      const d = Math.abs(el.currentTime - t);
      if (d > drift) drift = d;
      if (d > RESYNC_S && !el.seeking && !this.video.seeking) {
        el.currentTime = t;
        this.stats.resyncs++;
      }
      if (!this.video.paused && el.paused && !el.ended) el.play().catch(() => {});
    }
    this.stats.driftMs = drift * 1000;
    if (drift * 1000 > this.stats.maxDriftMs && !this.video.seeking) this.stats.maxDriftMs = drift * 1000;

    // After a pause the meters stay empty (the pause handler emptied them).
    const levels = this.ctx && !this.video.paused ? this.measure(t, now) : null;
    this.cb.frame?.(t, levels);
    if (!this.video.paused) this.requestFrame();
  };

  private measure(t: number, now: number): EngineLevels {
    const lv = this.levels;
    this.lanes.forEach((l, i) => {
      lv.tracks[i] = l.analyser ? peakDb(this.buf, l.analyser) : -Infinity;
    });
    lv.left = this.left ? peakDb(this.buf, this.left) : -Infinity;
    lv.right = this.right ? peakDb(this.buf, this.right) : -Infinity;

    const limiter = this.limiter;
    if (limiter) {
      const active = limiter.reduction < LIMITER_ACTIVE_DB;
      if (active !== this.limiting) {
        this.limiting = active;
        this.cb.limiter?.(active);
      }
    }

    // Watchdog: sound expected (an audible track has signal here) but the output is all zero.
    if (this.expectsSound(t) && lv.left === -Infinity && lv.right === -Infinity) {
      if (this.silentSince === 0) this.silentSince = now;
      else if (now - this.silentSince >= WATCHDOG_MS) this.useFallback();
    } else {
      this.silentSince = 0;
    }
    return lv;
  }

  private expectsSound(t: number): boolean {
    for (const l of this.lanes) {
      if (!l.el || !l.peaks || !l.audible || l.gainDb <= SILENT_DB || l.el.paused || l.el.readyState < 3) continue;
      const i = Math.floor(t * l.peaks.perSecond);
      for (let k = Math.max(0, i - 10); k <= i && k < l.peaks.values.length; k++) {
        if ((l.peaks.values[k] ?? 0) > EXPECT_SIGNAL_PEAK) return true;
      }
    }
    return false;
  }
}
