// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! [`AudioEngine`]: the audio thread and the supervisor thread.

use std::collections::HashMap;
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{FILETIME, HANDLE};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR, DEVICE_STATE_ACTIVE, IMMDevice, IMMDeviceEnumerator,
    eCapture, eConsole,
};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetThreadTimes, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;
use windows::core::{HRESULT, HSTRING};
use yoink_media::{HNS_PER_SEC, Hns, TRACK_COUNT, TrackId, pts_to_sample, sample_pts};
use yoink_win::{ComGuard, PreciseTimer, ProcessTable, QpcClock};

use crate::com::{device_id, enumerator, friendly_name};
use crate::error::AudioError;
use crate::feed::Capture;
use crate::router::{self, FeedKey, TREE_REACH};
use crate::sessions::{SessionProcess, SessionScanner};
use crate::timeline::{CAPACITY, Counters, FeedClock, MAX_PACKET_FRAMES, Timeline};
use crate::{PcmSink, RoutingPolicy, TrackStats};

/// Audio thread tick: 10 ms.
const TICK: Hns = HNS_PER_SEC / 100;
/// Supervisor scan interval.
const SCAN_INTERVAL: Duration = Duration::from_secs(2);
/// Delay before a failed feed or microphone is tried again.
const RETRY: Duration = Duration::from_secs(5);
/// Most feeds the audio thread holds (its vectors are allocated once with this capacity).
const MAX_FEEDS: usize = 64;
/// A device timestamp further than this from "now" is not trusted.
const STAMP_TOLERANCE: Hns = 2 * HNS_PER_SEC;
/// Peak value meaning silence, in dBFS.
const SILENCE_DB: f32 = -120.0;

/// CPU used by the engine's threads so far.
///
/// `audio` and `supervisor` come from `GetThreadTimes` (kernel + user), which Windows charges
/// in scheduler quanta of about 15.6 ms: a thread that runs for a few microseconds at a time is
/// under-reported, often as zero. The cycle counts (`QueryThreadCycleTime`) are exact; divide by
/// the processor's cycle rate to get time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThreadTimes {
    /// The audio thread, `GetThreadTimes`.
    pub audio: Hns,
    /// The supervisor thread, `GetThreadTimes`.
    pub supervisor: Hns,
    /// The audio thread, CPU cycles.
    pub audio_cycles: u64,
    /// The supervisor thread, CPU cycles.
    pub supervisor_cycles: u64,
}

/// Statistics shared between the audio thread (writer), the supervisor (descriptions) and
/// [`AudioEngine::stats`].
#[derive(Default)]
struct TrackShared {
    feeds: AtomicU32,
    gaps: AtomicU64,
    overlaps: AtomicU64,
    late: AtomicU64,
    untrusted: AtomicU64,
    resample: AtomicBool,
    /// Peak magnitude per channel as `f32` bits (non-negative, so the bit order is the numeric
    /// order and `fetch_max` works).
    peak: [AtomicU32; 2],
    description: Mutex<String>,
}

/// One capture client with its placement state, owned by the audio thread while it runs.
pub(crate) struct Feed {
    id: u64,
    track: TrackId,
    capture: Capture,
    clock: FeedClock,
}

enum ToAudio {
    Add(Feed),
    Remove(u64),
}

enum FromAudio {
    /// The feed returned an error and was taken out of service.
    Died(Feed, HRESULT),
    /// The feed was removed on request.
    Retired(Feed),
}

#[derive(Default)]
struct Mailbox {
    to_audio: Vec<ToAudio>,
    /// Pre-reserved by the supervisor so the audio thread never grows it.
    from_audio: Vec<FromAudio>,
}

#[derive(Default)]
struct Wake {
    policy: Option<RoutingPolicy>,
}

struct Shared {
    clock: QpcClock,
    stop: AtomicBool,
    /// Set by the audio thread when it reports a dead feed.
    feed_event: AtomicBool,
    wake: Mutex<Wake>,
    cv: Condvar,
    mailbox: Mutex<Mailbox>,
    tracks: [TrackShared; TRACK_COUNT],
    routes: Mutex<Vec<(SessionProcess, Option<TrackId>)>>,
    /// Linear mic gain as `f32` bits.
    mic_gain: AtomicU32,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn db_to_gain(db: f32) -> f32 {
    if db.is_finite() {
        10f32.powf(db.clamp(-60.0, 40.0) / 20.0)
    } else {
        1.0
    }
}

/// The running audio engine. Dropping it stops it, like [`stop`](Self::stop).
pub struct AudioEngine {
    shared: Arc<Shared>,
    audio: Option<JoinHandle<()>>,
    supervisor: Option<JoinHandle<()>>,
}

impl AudioEngine {
    /// Starts the audio and supervisor threads. Blocks of all three tracks start flowing to
    /// `sink` within one tick plus `LAG` (silence until feeds are open); feeds are activated by
    /// the supervisor right away and then every 2 seconds.
    pub fn start(
        clock: Arc<QpcClock>,
        policy: RoutingPolicy,
        sink: Box<dyn PcmSink>,
    ) -> Result<Self, AudioError> {
        let shared = Arc::new(Shared {
            clock: *clock,
            stop: AtomicBool::new(false),
            feed_event: AtomicBool::new(false),
            wake: Mutex::new(Wake::default()),
            cv: Condvar::new(),
            mailbox: Mutex::new(Mailbox {
                to_audio: Vec::with_capacity(MAX_FEEDS),
                from_audio: Vec::with_capacity(2 * MAX_FEEDS),
            }),
            tracks: Default::default(),
            routes: Mutex::new(Vec::new()),
            mic_gain: AtomicU32::new(db_to_gain(policy.mic_gain_db).to_bits()),
        });
        let timer = PreciseTimer::new()?;
        let s = shared.clone();
        let audio = std::thread::Builder::new()
            .name("yoink-audio".into())
            .spawn(move || audio_main(s, sink, timer))
            .map_err(|e| AudioError::Thread("audio", e))?;
        let mut engine = AudioEngine {
            shared: shared.clone(),
            audio: Some(audio),
            supervisor: None,
        };
        let s = shared;
        let sup = std::thread::Builder::new()
            .name("yoink-audio-supervisor".into())
            .spawn(move || supervisor_main(s, policy))
            .map_err(|e| AudioError::Thread("audio supervisor", e))?;
        engine.supervisor = Some(sup);
        Ok(engine)
    }

    /// Replaces the routing policy. Takes effect within about 100 ms (the supervisor wakes at
    /// once; activating new feeds may take longer). The mic gain applies at the next tick.
    pub fn set_policy(&self, policy: RoutingPolicy) {
        self.shared
            .mic_gain
            .store(db_to_gain(policy.mic_gain_db).to_bits(), Ordering::Relaxed);
        lock(&self.shared.wake).policy = Some(policy);
        self.shared.cv.notify_all();
    }

    /// Counters and levels per track, indexed by [`TrackId::index`]. Resets the peak levels.
    pub fn stats(&self) -> [TrackStats; TRACK_COUNT] {
        std::array::from_fn(|i| {
            let t = &self.shared.tracks[i];
            let peak = |c: usize| {
                let v = f32::from_bits(t.peak[c].swap(0, Ordering::Relaxed));
                if v > 1e-6 {
                    (20.0 * v.log10()).max(SILENCE_DB)
                } else {
                    SILENCE_DB
                }
            };
            TrackStats {
                feeds: t.feeds.load(Ordering::Relaxed),
                description: lock(&t.description).clone(),
                gaps: t.gaps.load(Ordering::Relaxed),
                overlaps: t.overlaps.load(Ordering::Relaxed),
                late: t.late.load(Ordering::Relaxed),
                resample_active: t.resample.load(Ordering::Relaxed),
                peak_dbfs: [peak(0), peak(1)],
                untrusted_stamps: t.untrusted.load(Ordering::Relaxed),
            }
        })
    }

    /// Which track each audio-playing process currently goes to (None = not recorded), as of the
    /// last supervisor scan.
    pub fn routes(&self) -> Vec<(SessionProcess, Option<TrackId>)> {
        lock(&self.shared.routes).clone()
    }

    /// CPU time used so far by the audio and supervisor threads. Addition to the contract, for
    /// the overhead readout.
    pub fn thread_times(&self) -> ThreadTimes {
        let t = |h: &Option<JoinHandle<()>>| h.as_ref().map(cpu_time).unwrap_or((0, 0));
        let (audio, audio_cycles) = t(&self.audio);
        let (supervisor, supervisor_cycles) = t(&self.supervisor);
        ThreadTimes {
            audio,
            supervisor,
            audio_cycles,
            supervisor_cycles,
        }
    }

    /// Stops both threads and joins them. Also happens on drop.
    pub fn stop(self) {
        drop(self);
    }

    fn shutdown(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        {
            let _g = lock(&self.shared.wake);
            self.shared.cv.notify_all();
        }
        // The audio thread first: it releases what it holds, then the supervisor releases
        // whatever is still in the mailbox.
        if let Some(h) = self.audio.take() {
            let _ = h.join();
        }
        if let Some(h) = self.supervisor.take() {
            let _ = h.join();
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// (`GetThreadTimes` kernel + user, `QueryThreadCycleTime`) of a thread.
fn cpu_time(h: &JoinHandle<()>) -> (Hns, u64) {
    let handle = HANDLE(h.as_raw_handle());
    let (mut c, mut e, mut k, mut u) = Default::default();
    let mut cycles = 0u64;
    // SAFETY: `handle` is the live thread handle owned by the JoinHandle (it stays valid until the
    // JoinHandle is joined or dropped, which cannot happen during this borrow); all out-pointers
    // point to writable locals.
    let (times, cyc) = unsafe {
        (
            GetThreadTimes(handle, &mut c, &mut e, &mut k, &mut u),
            QueryThreadCycleTime(handle, &mut cycles),
        )
    };
    let ft = |f: FILETIME| (((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64) as i64;
    (
        if times.is_ok() { ft(k) + ft(u) } else { 0 },
        if cyc.is_ok() { cycles } else { 0 },
    )
}

// ---------------------------------------------------------------------------------------------
// Audio thread
// ---------------------------------------------------------------------------------------------

struct AudioState {
    shared: Arc<Shared>,
    sink: Box<dyn PcmSink>,
    timelines: [Timeline; TRACK_COUNT],
    counters: [Counters; TRACK_COUNT],
    peaks: [[f32; 2]; TRACK_COUNT],
    feeds: Vec<Feed>,
    /// Events that did not fit into the mailbox (or found it locked).
    pending: Vec<FromAudio>,
    scratch: Vec<f32>,
    zeros: Vec<f32>,
}

fn audio_main(shared: Arc<Shared>, sink: Box<dyn PcmSink>, timer: PreciseTimer) {
    let _com = match ComGuard::init_mta() {
        Ok(g) => Some(g),
        Err(e) => {
            log::error!("audio thread: {e}");
            None
        }
    };
    // SAFETY: plain call on the current thread's pseudo handle.
    if let Err(e) = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) } {
        log::warn!("audio thread: SetThreadPriority failed: {e}");
    }
    let clock = shared.clock;
    let t0 = clock.now();
    let start = Timeline::due_end(pts_to_sample(t0));
    let mut st = AudioState {
        sink,
        timelines: std::array::from_fn(|_| Timeline::new(start)),
        counters: Default::default(),
        peaks: [[0.0; 2]; TRACK_COUNT],
        feeds: Vec::with_capacity(MAX_FEEDS),
        pending: Vec::with_capacity(2 * MAX_FEEDS),
        scratch: vec![0.0; 2 * (MAX_PACKET_FRAMES + 64)],
        zeros: vec![0.0; 2 * MAX_PACKET_FRAMES],
        shared,
    };
    let mut next = t0 + TICK;
    while !st.shared.stop.load(Ordering::Relaxed) {
        timer.sleep_until(&clock, next);
        let now = clock.now();
        // Absolute schedule; after a late wake, skip the missed ticks instead of running them.
        next += TICK;
        if next <= now {
            next += ((now - next) / TICK + 1) * TICK;
        }
        st.tick(now);
    }
    // Release everything on this (COM-initialized) thread.
    st.feeds.clear();
    let mut mb = lock(&st.shared.mailbox);
    mb.to_audio.clear();
}

impl AudioState {
    fn tick(&mut self, now: Hns) {
        self.exchange_mail();
        self.timelines[TrackId::Mic.index()]
            .set_gain(f32::from_bits(self.shared.mic_gain.load(Ordering::Relaxed)));

        let due = Timeline::due_end(pts_to_sample(now));
        // After a stall, emit what can no longer receive data before draining the devices, so
        // the ring has room for packets up to now.
        for t in TrackId::ALL {
            let tl = &mut self.timelines[t.index()];
            if due - tl.emitted() > CAPACITY / 2 {
                let sink = &mut self.sink;
                tl.emit_until(
                    due - CAPACITY / 2,
                    &mut self.peaks[t.index()],
                    &mut |i, pcm| sink.on_block(t, sample_pts(i), pcm),
                );
            }
        }

        // Drain every feed.
        let mut i = self.feeds.len();
        while i > 0 {
            i -= 1;
            let feed = &mut self.feeds[i];
            let ti = feed.track.index();
            let tl = &mut self.timelines[ti];
            let counters = &mut self.counters[ti];
            let scratch = &mut self.scratch;
            let zeros = &self.zeros;
            let clock = &self.shared.clock;
            let fc = &mut feed.clock;
            let r = feed.capture.poll(&mut |pk| {
                let dur = sample_pts(pk.frames as i64);
                let stamp = clock.boot_hns_to_hns(pk.qpc as i64);
                let trusted = pk.qpc != 0
                    && pk.flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 == 0
                    && (stamp - now).abs() <= STAMP_TOLERANCE;
                let t = if trusted {
                    stamp
                } else {
                    counters.untrusted += 1;
                    now - dur
                };
                let q = pts_to_sample(t);
                match pk.data {
                    Some(d) => fc.place(q, d, tl, scratch, counters),
                    None => {
                        let n = pk.frames.min(MAX_PACKET_FRAMES);
                        fc.place(q, &zeros[..2 * n], tl, scratch, counters)
                    }
                }
            });
            if let Err(hr) = r {
                let f = self.feeds.swap_remove(i);
                self.post(FromAudio::Died(f, hr));
                self.shared.feed_event.store(true, Ordering::Release);
                self.shared.cv.notify_all();
            }
        }

        if !self.pending.is_empty() {
            self.exchange_mail();
        }

        // Emit.
        for t in TrackId::ALL {
            let sink = &mut self.sink;
            self.timelines[t.index()].emit_until(due, &mut self.peaks[t.index()], &mut |i, pcm| {
                sink.on_block(t, sample_pts(i), pcm)
            });
        }
        self.publish();
    }

    fn post(&mut self, ev: FromAudio) {
        if self.pending.len() < self.pending.capacity() {
            self.pending.push(ev);
        } else {
            // Cannot happen (there are never more than MAX_FEEDS feeds); keep the no-allocation
            // promise and drop the feed here rather than grow the vector.
            drop(ev);
        }
    }

    /// Moves commands in and events out, without blocking and without allocating.
    fn exchange_mail(&mut self) {
        let shared = self.shared.clone();
        let Ok(mut mb) = shared.mailbox.try_lock() else {
            return;
        };
        while mb.from_audio.len() < mb.from_audio.capacity() {
            let Some(ev) = self.pending.pop() else { break };
            mb.from_audio.push(ev);
        }
        // `to_audio` is drained in place; neither vector changes capacity here.
        let mut k = 0;
        while k < mb.to_audio.len() {
            let cmd = mb.to_audio.swap_remove(k);
            match cmd {
                ToAudio::Add(feed) => {
                    if self.feeds.len() < self.feeds.capacity() {
                        self.feeds.push(feed);
                    } else if mb.from_audio.len() < mb.from_audio.capacity() {
                        mb.from_audio.push(FromAudio::Retired(feed));
                    } else {
                        // Put it back for the next tick.
                        mb.to_audio.push(ToAudio::Add(feed));
                        k += 1;
                    }
                }
                ToAudio::Remove(id) => {
                    if let Some(pos) = self.feeds.iter().position(|f| f.id == id) {
                        if mb.from_audio.len() < mb.from_audio.capacity() {
                            let f = self.feeds.swap_remove(pos);
                            mb.from_audio.push(FromAudio::Retired(f));
                        } else {
                            mb.to_audio.push(ToAudio::Remove(id));
                            k += 1;
                        }
                    }
                }
            }
        }
    }

    fn publish(&mut self) {
        for t in TrackId::ALL {
            let i = t.index();
            let sh = &self.shared.tracks[i];
            let c = std::mem::take(&mut self.counters[i]);
            if c.gaps != 0 {
                sh.gaps.fetch_add(c.gaps, Ordering::Relaxed);
            }
            if c.overlaps != 0 {
                sh.overlaps.fetch_add(c.overlaps, Ordering::Relaxed);
            }
            if c.late != 0 {
                sh.late.fetch_add(c.late, Ordering::Relaxed);
            }
            if c.untrusted != 0 {
                sh.untrusted.fetch_add(c.untrusted, Ordering::Relaxed);
            }
            for ch in 0..2 {
                let p = std::mem::take(&mut self.peaks[i][ch]);
                if p > 0.0 {
                    sh.peak[ch].fetch_max(p.to_bits(), Ordering::Relaxed);
                }
            }
            let mut n = 0;
            let mut res = false;
            for f in self.feeds.iter().filter(|f| f.track == t) {
                n += 1;
                res |= f.clock.resampling();
            }
            sh.feeds.store(n, Ordering::Relaxed);
            sh.resample.store(res, Ordering::Relaxed);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Supervisor thread
// ---------------------------------------------------------------------------------------------

struct RunningFeed {
    id: u64,
    key: FeedKey,
    track: TrackId,
}

struct MicFeed {
    id: u64,
    endpoint: String,
}

/// A running endpoint-loopback feed (device mode). Its identity is (endpoint id, track).
struct RunningEndpoint {
    id: u64,
    endpoint: String,
    track: TrackId,
}

struct Supervisor {
    shared: Arc<Shared>,
    policy: RoutingPolicy,
    en: IMMDeviceEnumerator,
    scanner: SessionScanner,
    next_id: u64,
    running: Vec<RunningFeed>,
    retry: HashMap<FeedKey, Instant>,
    endpoints: Vec<RunningEndpoint>,
    endpoint_retry: HashMap<(String, TrackId), Instant>,
    mic: Option<MicFeed>,
    mic_retry: Option<Instant>,
}

fn supervisor_main(shared: Arc<Shared>, policy: RoutingPolicy) {
    let _com = match ComGuard::init_mta() {
        Ok(g) => Some(g),
        Err(e) => {
            log::error!("audio supervisor: {e}");
            None
        }
    };
    let (en, scanner) = match (enumerator(), SessionScanner::new()) {
        (Ok(en), Ok(sc)) => (en, sc),
        (Err(e), _) | (_, Err(e)) => {
            log::error!("audio supervisor cannot start: {e}; all tracks stay silent");
            for t in &shared.tracks {
                *lock(&t.description) = "Unavailable".into();
            }
            wait_for_stop(&shared);
            drain_mailbox(&shared);
            return;
        }
    };
    let mut sup = Supervisor {
        shared: shared.clone(),
        policy,
        en,
        scanner,
        next_id: 1,
        running: Vec::new(),
        retry: HashMap::new(),
        endpoints: Vec::new(),
        endpoint_retry: HashMap::new(),
        mic: None,
        mic_retry: None,
    };
    let mut next_scan = Instant::now();
    loop {
        let new_policy = {
            let mut w = lock(&shared.wake);
            loop {
                if shared.stop.load(Ordering::SeqCst)
                    || w.policy.is_some()
                    || shared.feed_event.load(Ordering::Acquire)
                {
                    break;
                }
                let now = Instant::now();
                if now >= next_scan {
                    break;
                }
                w = shared
                    .cv
                    .wait_timeout(w, next_scan - now)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
            w.policy.take()
        };
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        shared.feed_event.store(false, Ordering::Release);
        if let Some(p) = new_policy {
            sup.policy = p;
        }
        sup.handle_events();
        sup.scan();
        next_scan = Instant::now() + SCAN_INTERVAL;
    }
    drain_mailbox(&shared);
}

fn wait_for_stop(shared: &Shared) {
    let mut w = lock(&shared.wake);
    while !shared.stop.load(Ordering::SeqCst) {
        w = shared.cv.wait(w).unwrap_or_else(|e| e.into_inner());
    }
}

/// Stops and releases every feed left in the mailbox (at shutdown, after the audio thread ended).
fn drain_mailbox(shared: &Shared) {
    let mut mb = lock(&shared.mailbox);
    for cmd in mb.to_audio.drain(..) {
        if let ToAudio::Add(f) = cmd {
            f.capture.stop();
        }
    }
    for ev in mb.from_audio.drain(..) {
        match ev {
            FromAudio::Died(f, _) | FromAudio::Retired(f) => f.capture.stop(),
        }
    }
}

impl Supervisor {
    fn send(&self, cmd: ToAudio) {
        let mut mb = lock(&self.shared.mailbox);
        mb.to_audio.push(cmd);
        let need = 2 * MAX_FEEDS;
        if mb.from_audio.capacity() < need {
            let extra = need - mb.from_audio.len();
            mb.from_audio.reserve(extra);
        }
    }

    fn handle_events(&mut self) {
        let events: Vec<FromAudio> = {
            let mut mb = lock(&self.shared.mailbox);
            // Not mem::take: the vector's capacity must stay for the audio thread.
            let mut v = Vec::with_capacity(mb.from_audio.len());
            v.append(&mut mb.from_audio);
            v
        };
        let now = Instant::now();
        for ev in events {
            match ev {
                FromAudio::Died(f, hr) => {
                    f.capture.stop();
                    if self.mic.as_ref().is_some_and(|m| m.id == f.id) {
                        log::warn!("microphone feed failed ({hr}); retrying in 5 s");
                        self.mic = None;
                        self.mic_retry = Some(now + RETRY);
                    } else if let Some(pos) = self.running.iter().position(|r| r.id == f.id) {
                        let r = self.running.swap_remove(pos);
                        log::info!("{} feed on pid {} ended ({hr})", r.track.name(), r.key.pid);
                        self.retry.insert(r.key, now + RETRY);
                    } else if let Some(pos) = self.endpoints.iter().position(|r| r.id == f.id) {
                        let r = self.endpoints.swap_remove(pos);
                        log::info!(
                            "{} output feed ended ({hr}); retrying in 5 s",
                            r.track.name()
                        );
                        self.endpoint_retry
                            .insert((r.endpoint, r.track), now + RETRY);
                    }
                }
                FromAudio::Retired(f) => f.capture.stop(),
            }
        }
    }

    fn scan(&mut self) {
        let now = Instant::now();
        let table = if self.policy.uses_app_mode() {
            match ProcessTable::snapshot() {
                Ok(t) => Some(t),
                Err(e) => {
                    log::warn!("process snapshot failed: {e}");
                    None
                }
            }
        } else {
            Some(ProcessTable::default())
        };
        let resolve_default = self.policy.records_default_output();
        let sessions = self.scanner.scan(resolve_default).unwrap_or_else(|e| {
            log::warn!("audio session scan failed: {e}");
            Default::default()
        });
        if let Some(table) = table {
            let plan = router::plan(
                &table,
                &sessions.pids(),
                self.scanner.outputs(),
                &self.policy,
                TREE_REACH,
            );
            self.apply_endpoint_plan(&plan, now);
            let running: Vec<(FeedKey, TrackId)> =
                self.running.iter().map(|r| (r.key, r.track)).collect();
            let diff = plan.diff(&running);
            for (key, track) in &diff.close {
                if let Some(pos) = self
                    .running
                    .iter()
                    .position(|r| r.key == *key && r.track == *track)
                {
                    let r = self.running.swap_remove(pos);
                    log::debug!("closing {} feed on pid {}", track.name(), key.pid);
                    self.send(ToAudio::Remove(r.id));
                }
            }
            for f in &diff.open {
                if self.retry.get(&f.key).is_some_and(|&t| now < t) {
                    continue;
                }
                if self.running.len() + self.endpoints.len() + 1 >= MAX_FEEDS {
                    log::warn!("feed limit reached; not recording pid {}", f.key.pid);
                    break;
                }
                match Capture::open_process_loopback(f.key.pid) {
                    Ok(capture) => {
                        self.retry.remove(&f.key);
                        let id = self.next_id;
                        self.next_id += 1;
                        log::info!(
                            "{} feed on {} (pid {}){}",
                            f.track.name(),
                            f.exe,
                            f.key.pid,
                            if f.root { ", root" } else { "" }
                        );
                        self.send(ToAudio::Add(Feed {
                            id,
                            track: f.track,
                            capture,
                            clock: FeedClock::new(),
                        }));
                        self.running.push(RunningFeed {
                            id,
                            key: f.key,
                            track: f.track,
                        });
                    }
                    Err(e) => {
                        log::warn!(
                            "process loopback on {} (pid {}) failed: {e}; retrying in 5 s",
                            f.exe,
                            f.key.pid
                        );
                        self.retry.insert(f.key, now + RETRY);
                    }
                }
                if self.shared.stop.load(Ordering::SeqCst) {
                    return;
                }
            }
            self.retry
                .retain(|k, _| table.get(k.pid).is_some_and(|e| e.created == k.created));
            if !plan.skipped.is_empty() {
                log::debug!("leak guard skipped: {:?}", plan.skipped);
            }
            *lock(&self.shared.tracks[TrackId::Game.index()].description) =
                plan.game_description.clone();
            *lock(&self.shared.tracks[TrackId::Comms.index()].description) =
                plan.comms_description.clone();
            let procs = sessions.with_exe(&table);
            *lock(&self.shared.routes) = procs
                .into_iter()
                .zip(plan.ownership.iter().map(|(_, t)| *t))
                .collect();
        }
        self.manage_mic(now);
    }

    /// Device mode (D-50): closes the endpoint feeds the plan no longer has (a track back in app
    /// mode, another output chosen, the default output moved, the output gone) and opens the new
    /// ones. Activation runs here, on the supervisor thread; a failure is logged and retried
    /// after 5 s.
    fn apply_endpoint_plan(&mut self, plan: &router::RoutingPlan, now: Instant) {
        let running: Vec<(String, TrackId)> = self
            .endpoints
            .iter()
            .map(|r| (r.endpoint.clone(), r.track))
            .collect();
        let diff = plan.endpoint_diff(&running);
        for (endpoint, track) in &diff.close {
            if let Some(pos) = self
                .endpoints
                .iter()
                .position(|r| r.endpoint == *endpoint && r.track == *track)
            {
                let r = self.endpoints.swap_remove(pos);
                log::info!("closing the {} output feed", track.name());
                self.send(ToAudio::Remove(r.id));
            }
        }
        // Retries for outputs that are no longer planned are dropped.
        self.endpoint_retry.retain(|(e, t), _| {
            plan.endpoint_feeds
                .iter()
                .any(|f| f.endpoint_id == *e && f.track == *t)
        });
        for f in &diff.open {
            let key = (f.endpoint_id.clone(), f.track);
            if self.endpoint_retry.get(&key).is_some_and(|&t| now < t) {
                continue;
            }
            if self.running.len() + self.endpoints.len() + 1 >= MAX_FEEDS {
                log::warn!("feed limit reached; not recording output \"{}\"", f.name);
                break;
            }
            // SAFETY: plain COM call on a live enumerator.
            let dev = unsafe { self.en.GetDevice(&HSTRING::from(f.endpoint_id.as_str())) };
            let opened = match dev {
                Ok(dev) => Capture::open_endpoint_loopback(&dev),
                Err(e) => Err(AudioError::Windows {
                    context: "IMMDeviceEnumerator::GetDevice",
                    source: e,
                }),
            };
            match opened {
                Ok(capture) => {
                    self.endpoint_retry.remove(&key);
                    let id = self.next_id;
                    self.next_id += 1;
                    log::info!("{} feed on output \"{}\"", f.track.name(), f.name);
                    self.send(ToAudio::Add(Feed {
                        id,
                        track: f.track,
                        capture,
                        clock: FeedClock::new(),
                    }));
                    self.endpoints.push(RunningEndpoint {
                        id,
                        endpoint: f.endpoint_id.clone(),
                        track: f.track,
                    });
                }
                Err(e) => {
                    log::warn!(
                        "endpoint loopback on output \"{}\" for the {} track failed: {e}; \
                         retrying in 5 s",
                        f.name,
                        f.track.name()
                    );
                    self.endpoint_retry.insert(key, now + RETRY);
                }
            }
        }
    }

    fn manage_mic(&mut self, now: Instant) {
        let desc = &self.shared.tracks[TrackId::Mic.index()].description;
        if !self.policy.mic_enabled {
            if let Some(m) = self.mic.take() {
                self.send(ToAudio::Remove(m.id));
            }
            *lock(desc) = "Disabled".into();
            return;
        }
        // SAFETY: plain COM calls on a live enumerator.
        let dev: Option<IMMDevice> = unsafe {
            match &self.policy.mic_device {
                Some(id) => self.en.GetDevice(&HSTRING::from(id.as_str())).ok(),
                None => self.en.GetDefaultAudioEndpoint(eCapture, eConsole).ok(),
            }
        }
        // SAFETY: plain COM call on a live device.
        .filter(|d| unsafe { d.GetState() }.is_ok_and(|s| s == DEVICE_STATE_ACTIVE));
        let dev_id = dev.as_ref().and_then(|d| device_id(d).ok());
        if let Some(m) = &self.mic {
            if dev_id.as_deref() == Some(m.endpoint.as_str()) {
                return;
            }
            log::info!("microphone endpoint changed; reopening");
            let id = m.id;
            self.mic = None;
            self.mic_retry = None;
            self.send(ToAudio::Remove(id));
        }
        if self.mic_retry.is_some_and(|t| now < t) {
            *lock(desc) = "No microphone".into();
            return;
        }
        let (Some(dev), Some(endpoint)) = (dev, dev_id) else {
            self.mic_retry = Some(now + RETRY);
            *lock(desc) = "No microphone".into();
            return;
        };
        match Capture::open_endpoint(&dev) {
            Ok(capture) => {
                let id = self.next_id;
                self.next_id += 1;
                self.send(ToAudio::Add(Feed {
                    id,
                    track: TrackId::Mic,
                    capture,
                    clock: FeedClock::new(),
                }));
                self.mic = Some(MicFeed { id, endpoint });
                self.mic_retry = None;
                let name = friendly_name(&dev).unwrap_or_else(|| "Microphone".into());
                log::info!("microphone: {name}");
                *lock(desc) = name;
            }
            Err(e) => {
                log::warn!("opening the microphone failed: {e}; retrying in 5 s");
                self.mic_retry = Some(now + RETRY);
                *lock(desc) = "No microphone".into();
            }
        }
    }
}
