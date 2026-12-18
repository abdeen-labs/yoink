// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Process tuning (architecture 11.2, D-15, D-16) and the samplers behind the overhead readout
//! (architecture 11.6).
//!
//! Every tuning function affects the calling process or thread only and may be called more than
//! once. The samplers are meant to run about once a second for hours: they reuse their buffers and
//! do not allocate in steady state.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Memory::{
    GetProcessWorkingSetSizeEx, QUOTA_LIMITS_HARDWS_MAX_DISABLE, QUOTA_LIMITS_HARDWS_MIN_ENABLE,
    SetProcessWorkingSetSizeEx,
};
use windows::Win32::System::Performance::{
    PDH_CSTATUS_INVALID_DATA, PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_NO_INSTANCE,
    PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
    PDH_INVALID_DATA, PDH_MORE_DATA, PDH_NO_DATA, PdhAddEnglishCounterW, PdhCloseQuery,
    PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{
    ALL_PROCESSOR_GROUPS, BELOW_NORMAL_PRIORITY_CLASS, GetActiveProcessorCount, GetCurrentProcess,
    GetCurrentThread, GetProcessTimes, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    ProcessPowerThrottling, SetPriorityClass, SetProcessInformation, SetThreadDescription,
    SetThreadPriority, THREAD_PRIORITY, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_HIGHEST,
    THREAD_PRIORITY_NORMAL,
};
use windows::core::{HRESULT, PCWSTR};
use yoink_media::Hns;

use crate::clock::QpcClock;
use crate::error::{Error, Result, ResultExt};
use crate::util::to_wide;

/// Margin added above the minimum when the current maximum working set is not larger than it.
const WORKING_SET_MAX_MARGIN: u64 = 64 << 20;

/// How long a failed [`GpuSampler`] waits before it tries PDH again.
const GPU_RETRY: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------------------------------------
// Process and thread tuning
// ---------------------------------------------------------------------------------------------

/// `SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS)`.
///
/// Not background mode: `PROCESS_MODE_BACKGROUND_BEGIN` would also lower I/O and memory priority
/// and trim the working set (D-15, D-16).
pub fn set_process_below_normal() -> Result<()> {
    // SAFETY: the pseudo handle of the current process is always valid and has full access.
    unsafe { SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS) }
        .ctx("SetPriorityClass")
}

/// Opts out of EcoQoS / power throttling: `SetProcessInformation(ProcessPowerThrottling)` with
/// `ControlMask = PROCESS_POWER_THROTTLING_EXECUTION_SPEED` and `StateMask = 0`, so Windows does
/// not park the encoder threads on efficiency cores or clock them down when the daemon has no
/// visible window.
pub fn disable_power_throttling() -> Result<()> {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    // SAFETY: `state` is a valid PROCESS_POWER_THROTTLING_STATE that outlives the call and the size
    // passed is its size; the pseudo handle of the current process is always valid.
    unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    }
    .ctx("SetProcessInformation(ProcessPowerThrottling)")
}

/// Working-set limits of the current process as read back by `GetProcessWorkingSetSizeEx`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkingSetLimits {
    /// Minimum working set in bytes.
    pub min_bytes: u64,
    /// Maximum working set in bytes.
    pub max_bytes: u64,
    /// Whether the minimum is a hard minimum (`QUOTA_LIMITS_HARDWS_MIN_ENABLE`).
    pub hard_min: bool,
}

/// Current working-set limits of the calling process.
pub fn working_set_limits() -> Result<WorkingSetLimits> {
    let mut min = 0usize;
    let mut max = 0usize;
    let mut flags = 0u32;
    // SAFETY: the out-pointers point to writable locals; the pseudo handle is always valid.
    unsafe { GetProcessWorkingSetSizeEx(GetCurrentProcess(), &mut min, &mut max, &mut flags) }
        .ok()
        .ctx("GetProcessWorkingSetSizeEx")?;
    Ok(WorkingSetLimits {
        min_bytes: min as u64,
        max_bytes: max as u64,
        hard_min: flags & QUOTA_LIMITS_HARDWS_MIN_ENABLE.0 != 0,
    })
}

/// Raises the minimum working set to `min_bytes` as a hard minimum, so the replay buffer is not
/// paged out while a game pressures memory (D-15):
/// `SetProcessWorkingSetSizeEx(min, max, QUOTA_LIMITS_HARDWS_MIN_ENABLE |
/// QUOTA_LIMITS_HARDWS_MAX_DISABLE)`.
///
/// The maximum stays soft. It is the current maximum when that is larger than `min_bytes`,
/// otherwise `min_bytes` plus 64 MiB. Returns the limits read back afterwards.
pub fn set_min_working_set(min_bytes: u64) -> Result<WorkingSetLimits> {
    let current = working_set_limits()?;
    let max_bytes = working_set_max_for(min_bytes, current.max_bytes);
    let (Ok(min), Ok(max)) = (usize::try_from(min_bytes), usize::try_from(max_bytes)) else {
        return Err(Error::Message(format!(
            "working set of {min_bytes} bytes does not fit in usize"
        )));
    };
    // SAFETY: the pseudo handle of the current process is always valid and has
    // PROCESS_SET_QUOTA access; min < max as the API requires.
    unsafe {
        SetProcessWorkingSetSizeEx(
            GetCurrentProcess(),
            min,
            max,
            QUOTA_LIMITS_HARDWS_MIN_ENABLE | QUOTA_LIMITS_HARDWS_MAX_DISABLE,
        )
    }
    .ctx("SetProcessWorkingSetSizeEx")?;
    working_set_limits()
}

/// The maximum to pass with a new minimum: the current maximum if it is above the minimum,
/// otherwise the minimum plus a margin.
fn working_set_max_for(min_bytes: u64, current_max: u64) -> u64 {
    if current_max > min_bytes {
        current_max
    } else {
        min_bytes.saturating_add(WORKING_SET_MAX_MARGIN)
    }
}

/// Thread priority inside the process's priority class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadPriority {
    /// `THREAD_PRIORITY_NORMAL`.
    Normal,
    /// `THREAD_PRIORITY_ABOVE_NORMAL`.
    AboveNormal,
    /// `THREAD_PRIORITY_HIGHEST`.
    Highest,
}

impl ThreadPriority {
    fn to_win32(self) -> THREAD_PRIORITY {
        match self {
            ThreadPriority::Normal => THREAD_PRIORITY_NORMAL,
            ThreadPriority::AboveNormal => THREAD_PRIORITY_ABOVE_NORMAL,
            ThreadPriority::Highest => THREAD_PRIORITY_HIGHEST,
        }
    }
}

/// `SetThreadPriority` on the calling thread. (The process is below normal, so `Highest` here
/// still sits level with, not above, a normal-priority game thread: base priority 8.)
pub fn set_current_thread_priority(p: ThreadPriority) -> Result<()> {
    // SAFETY: the pseudo handle of the current thread is always valid and has full access.
    unsafe { SetThreadPriority(GetCurrentThread(), p.to_win32()) }.ctx("SetThreadPriority")
}

/// `SetThreadDescription` on the calling thread (shows up in debuggers and traces). Failure is
/// ignored.
pub fn set_current_thread_name(name: &str) {
    let wide = to_wide(name);
    // SAFETY: `wide` is NUL-terminated UTF-16 that outlives the call; the pseudo handle of the
    // current thread is always valid.
    if let Err(e) = unsafe { SetThreadDescription(GetCurrentThread(), PCWSTR(wide.as_ptr())) } {
        log::debug!("SetThreadDescription({name:?}) failed: {e}");
    }
}

/// Number of logical processors in all processor groups (at least 1).
pub fn logical_processor_count() -> u32 {
    // SAFETY: plain call with the documented "all groups" value.
    unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1)
}

// ---------------------------------------------------------------------------------------------
// Process sampler
// ---------------------------------------------------------------------------------------------

/// One reading of the current process's overhead.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProcessSample {
    /// CPU time used since the previous sample, as a share of one logical core (100 = one core).
    pub cpu_core_percent: f32,
    /// The same as a share of the whole machine (core percent / logical processors).
    pub cpu_total_percent: f32,
    /// Working set in bytes.
    pub working_set_bytes: u64,
    /// Private bytes (`PrivateUsage` of `PROCESS_MEMORY_COUNTERS_EX`).
    pub private_bytes: u64,
}

/// Samples CPU and memory of the current process.
///
/// CPU comes from `GetProcessTimes` deltas (kernel + user) over wall time measured with
/// `QueryPerformanceCounter`; the first sample reports 0 CPU. A failed call reports zeros for the
/// affected fields (it does not happen for the current process in practice).
#[derive(Debug)]
pub struct ProcessSampler {
    clock: QpcClock,
    logical: u32,
    /// Wall time and kernel + user CPU time (both in 100 ns) of the previous sample.
    prev: Option<(Hns, u64)>,
}

impl ProcessSampler {
    /// Creates a sampler. Does not take a sample.
    pub fn new() -> Self {
        Self {
            clock: QpcClock::new(),
            logical: logical_processor_count(),
            prev: None,
        }
    }

    /// Takes a sample.
    pub fn sample(&mut self) -> ProcessSample {
        let wall = self.clock.now();
        let cpu = process_cpu_hns();
        let (core, total) = match (self.prev, cpu) {
            (Some((prev_wall, prev_cpu)), Some(cpu)) => {
                cpu_percent(cpu.saturating_sub(prev_cpu), wall - prev_wall, self.logical)
            }
            _ => (0.0, 0.0),
        };
        if let Some(cpu) = cpu {
            self.prev = Some((wall, cpu));
        }
        let (working_set_bytes, private_bytes) = process_memory().unwrap_or((0, 0));
        ProcessSample {
            cpu_core_percent: core,
            cpu_total_percent: total,
            working_set_bytes,
            private_bytes,
        }
    }
}

impl Default for ProcessSampler {
    fn default() -> Self {
        Self::new()
    }
}

/// CPU share of `cpu_hns` over a wall interval of `wall_hns`, as (percent of one core, percent of
/// the machine with `logical` processors). Zero for an empty or negative interval.
fn cpu_percent(cpu_hns: u64, wall_hns: Hns, logical: u32) -> (f32, f32) {
    if wall_hns <= 0 {
        return (0.0, 0.0);
    }
    let core = (cpu_hns as f64 * 100.0 / wall_hns as f64) as f32;
    (core, core / logical.max(1) as f32)
}

/// Kernel + user time of the current process in 100 ns units.
fn process_cpu_hns() -> Option<u64> {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: the pseudo handle of the current process is always valid and all four out-pointers
    // point to writable locals.
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    }
    .ok()?;
    Some(filetime_u64(kernel) + filetime_u64(user))
}

fn filetime_u64(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

/// (working set, private bytes) of the current process.
fn process_memory() -> Option<(u64, u64)> {
    let mut c = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: `c` is a writable PROCESS_MEMORY_COUNTERS_EX, which starts with the fields of
    // PROCESS_MEMORY_COUNTERS, and `cb` tells the API its full size.
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut c).cast::<PROCESS_MEMORY_COUNTERS>(),
            c.cb,
        )
    }
    .ok()?;
    Some((c.WorkingSetSize as u64, c.PrivateUsage as u64))
}

// ---------------------------------------------------------------------------------------------
// GPU sampler
// ---------------------------------------------------------------------------------------------

/// Per-process GPU engine utilisation, in percent. Each field is the sum over this process's
/// engines of that type, so it can exceed 100 when a GPU has several engines of the type.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuSample {
    /// Engines of type `VideoEncode`.
    pub video_encode_percent: f32,
    /// Engines of type `3D`.
    pub d3d_percent: f32,
    /// Engines of type `VideoProcessing`.
    pub video_processing_percent: f32,
    /// Engines of type `Copy`.
    pub copy_percent: f32,
}

/// Per-process GPU engine utilisation from the PDH counter set "GPU Engine":
/// `\GPU Engine(pid_<pid>_*)\Utilization Percentage`, grouped by the `engtype_<Type>` part of
/// each instance name.
///
/// The query is created lazily on the first [`sample`](Self::sample); the first sample after
/// creation returns zeros because rate counters need two collections. If PDH fails, `sample`
/// returns the error once, then returns zeros without touching PDH and tries again at most every
/// 30 seconds. Dropping the sampler closes the query.
#[derive(Debug)]
pub struct GpuSampler {
    pid: u32,
    state: GpuState,
    /// Backing store for `PdhGetFormattedCounterArrayW` (item array followed by the instance
    /// names it points to). `u64` elements keep the items 8-byte aligned.
    buf: Vec<u64>,
    /// Number of valid items in `buf` from the last successful read.
    items: u32,
}

#[derive(Debug)]
enum GpuState {
    /// No query yet.
    Idle,
    /// Query open and collected at least once.
    Active(PdhQuery),
    /// PDH failed; try again at `retry_at`.
    Failed { retry_at: Instant },
}

impl GpuSampler {
    /// Creates a sampler for process `pid`. Cheap: does not touch PDH yet.
    pub fn new(pid: u32) -> Self {
        Self {
            pid,
            state: GpuState::Idle,
            buf: Vec::new(),
            items: 0,
        }
    }

    /// Collects the counters and returns the utilisation since the previous collection. Call it
    /// about once per second.
    pub fn sample(&mut self) -> Result<GpuSample> {
        match &self.state {
            GpuState::Active(_) => {}
            GpuState::Idle => return self.open(true),
            GpuState::Failed { retry_at } => {
                if Instant::now() < *retry_at {
                    return Ok(GpuSample::default());
                }
                return self.open(false);
            }
        }
        match self.collect_and_read() {
            Ok(s) => Ok(s),
            Err(e) => {
                self.fail();
                Err(e)
            }
        }
    }

    /// Engine types (the part after `engtype_`) of this process's instances in the last
    /// successful sample, sorted and without duplicates. Allocates; meant for diagnostics.
    pub fn engine_types(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .items()
            .iter()
            .filter_map(|item| {
                // SAFETY: `szName` was written by PDH into `self.buf`, which has not been touched
                // since; it is a NUL-terminated UTF-16 string or null.
                let name = unsafe { wide_cstr(item.szName.0) };
                parse_engine_instance(name, self.pid).map(String::from_utf16_lossy)
            })
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// Opens the query and makes the first collection. Returns zeros on success. On failure the
    /// error is returned when `report` is set (the first failure), otherwise logged.
    fn open(&mut self, report: bool) -> Result<GpuSample> {
        self.items = 0;
        let opened = PdhQuery::open(self.pid).and_then(|q| {
            // SAFETY: `q.query` is a live query handle owned by `q`.
            collect_status(unsafe { PdhCollectQueryData(q.query) })?;
            Ok(q)
        });
        match opened {
            Ok(q) => {
                self.state = GpuState::Active(q);
                Ok(GpuSample::default())
            }
            Err(e) => {
                self.fail();
                if report {
                    Err(e)
                } else {
                    log::debug!("GPU engine counters still unavailable: {e}");
                    Ok(GpuSample::default())
                }
            }
        }
    }

    fn fail(&mut self) {
        // Dropping the old state closes any open query.
        self.state = GpuState::Failed {
            retry_at: Instant::now() + GPU_RETRY,
        };
        self.items = 0;
    }

    fn collect_and_read(&mut self) -> Result<GpuSample> {
        let GpuState::Active(q) = &self.state else {
            return Ok(GpuSample::default());
        };
        let counter = q.counter;
        // SAFETY: `q.query` is a live query handle owned by `q`.
        let status = unsafe { PdhCollectQueryData(q.query) };
        self.items = 0;
        collect_status(status)?;
        self.items = read_counter_array(counter, &mut self.buf)?;
        let mut s = GpuSample::default();
        for item in self.items() {
            let v = item.FmtValue;
            if v.CStatus != PDH_CSTATUS_VALID_DATA && v.CStatus != PDH_CSTATUS_NEW_DATA {
                continue;
            }
            // SAFETY: PDH_FMT_DOUBLE was requested, so the union holds a double.
            let value = unsafe { v.Anonymous.doubleValue };
            if !value.is_finite() || value <= 0.0 {
                continue;
            }
            // SAFETY: `szName` points into `self.buf`, written by the read above; it is a
            // NUL-terminated UTF-16 string or null.
            let name = unsafe { wide_cstr(item.szName.0) };
            let Some(engine) = parse_engine_instance(name, self.pid) else {
                continue;
            };
            let slot = match classify_engine(engine) {
                EngineKind::VideoEncode => &mut s.video_encode_percent,
                EngineKind::D3d => &mut s.d3d_percent,
                EngineKind::VideoProcessing => &mut s.video_processing_percent,
                EngineKind::Copy => &mut s.copy_percent,
                EngineKind::Other => continue,
            };
            *slot += value as f32;
        }
        Ok(s)
    }

    /// The items of the last successful read.
    fn items(&self) -> &[PDH_FMT_COUNTERVALUE_ITEM_W] {
        let n = self.items as usize;
        if n == 0 {
            return &[];
        }
        debug_assert!(n * size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>() <= self.buf.len() * 8);
        // SAFETY: PDH wrote `n` initialised items at the start of `self.buf`, which is 8-byte
        // aligned (as the item type requires) and large enough; `self.items` is reset whenever the
        // buffer is resized or rewritten without success.
        unsafe { std::slice::from_raw_parts(self.buf.as_ptr().cast(), n) }
    }
}

/// An open PDH query with one wildcard counter. Closed on drop.
#[derive(Debug)]
struct PdhQuery {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

// SAFETY: PDH query and counter handles are process-wide and may be used from any thread. The
// owner (`GpuSampler`) needs `&mut self` to use them, so they are never used concurrently.
unsafe impl Send for PdhQuery {}

impl PdhQuery {
    fn open(pid: u32) -> Result<Self> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: a null data source means real-time data; `query` is a writable local.
        let status = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) };
        pdh(status, "PdhOpenQueryW")?;
        let mut q = PdhQuery {
            query,
            counter: PDH_HCOUNTER::default(),
        };
        let path = to_wide(&format!(
            "\\GPU Engine(pid_{pid}_*)\\Utilization Percentage"
        ));
        // SAFETY: `q.query` is live, `path` is NUL-terminated UTF-16 that outlives the call and
        // `q.counter` is writable. The counter belongs to the query and is closed with it.
        let status =
            unsafe { PdhAddEnglishCounterW(q.query, PCWSTR(path.as_ptr()), 0, &mut q.counter) };
        pdh(status, "PdhAddEnglishCounterW(GPU Engine)")?;
        Ok(q)
    }
}

impl Drop for PdhQuery {
    fn drop(&mut self) {
        // SAFETY: the query handle came from a successful PdhOpenQueryW, is owned by this value
        // and is closed exactly once; closing it also removes its counters.
        let _ = unsafe { PdhCloseQuery(self.query) };
    }
}

/// Reads the formatted counter array into `buf`, growing it when PDH asks for more. Returns the
/// number of items. "No data" and "no instance" yield zero items.
fn read_counter_array(counter: PDH_HCOUNTER, buf: &mut Vec<u64>) -> Result<u32> {
    // Instances can appear between the size query and the read, so retry a few times.
    for _ in 0..4 {
        let mut size_bytes = u32::try_from(buf.len() * 8).unwrap_or(u32::MAX);
        let mut count = 0u32;
        let ptr = if buf.is_empty() {
            None
        } else {
            Some(buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>())
        };
        // SAFETY: `ptr` is null with a zero size, or points to `size_bytes` writable bytes that
        // are 8-byte aligned; `counter` is a live counter handle.
        let status = unsafe {
            PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size_bytes, &mut count, ptr)
        };
        match status {
            0 => return Ok(count),
            PDH_MORE_DATA => {
                // Leave room for instances that appear before the next read.
                let words = (size_bytes as usize).div_ceil(8) + 256;
                buf.resize(words.max(buf.len()), 0);
            }
            PDH_NO_DATA | PDH_CSTATUS_NO_INSTANCE | PDH_CSTATUS_INVALID_DATA | PDH_INVALID_DATA => {
                return Ok(0);
            }
            other => return Err(pdh_error(other, "PdhGetFormattedCounterArrayW")),
        }
    }
    Err(Error::Message(
        "PdhGetFormattedCounterArrayW kept asking for a larger buffer".into(),
    ))
}

/// Converts a PDH status into a `Result`, with `context` as the API name.
fn pdh(status: u32, context: &'static str) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(pdh_error(status, context))
    }
}

fn pdh_error(status: u32, context: &'static str) -> Error {
    Error::Windows {
        context,
        source: windows::core::Error::from_hresult(HRESULT(status as i32)),
    }
}

/// Checks the status of `PdhCollectQueryData`; "no data" (no instance matched yet) is success.
fn collect_status(status: u32) -> Result<()> {
    if status == 0 || status == PDH_NO_DATA {
        Ok(())
    } else {
        Err(pdh_error(status, "PdhCollectQueryData"))
    }
}

/// The UTF-16 string at `p` up to its NUL; empty for null.
///
/// # Safety
/// `p` is null or points to a NUL-terminated UTF-16 string that lives as long as the returned
/// slice is used.
unsafe fn wide_cstr<'a>(p: *const u16) -> &'a [u16] {
    if p.is_null() {
        return &[];
    }
    let mut n = 0;
    // SAFETY: the caller guarantees a NUL terminator, so every read up to it is in bounds.
    while unsafe { *p.add(n) } != 0 {
        n += 1;
    }
    // SAFETY: the `n` elements before the terminator were just read.
    unsafe { std::slice::from_raw_parts(p, n) }
}

/// Engine types the readout cares about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EngineKind {
    VideoEncode,
    D3d,
    VideoProcessing,
    Copy,
    Other,
}

/// Parses a "GPU Engine" instance name such as
/// `pid_1234_luid_0x00000000_0x0000D2A6_phys_0_eng_5_engtype_VideoEncode`. Returns the engine
/// type (the text after the last `engtype_`) when the name belongs to exactly `pid`, else None.
fn parse_engine_instance(name: &[u16], pid: u32) -> Option<&[u16]> {
    let rest = strip_ascii_prefix(name, b"pid_")?;
    let digits = rest.iter().take_while(|&&c| is_ascii_digit(c)).count();
    if digits == 0 || digits > 10 || rest.get(digits) != Some(&(b'_' as u16)) {
        return None;
    }
    let mut value = 0u64;
    for &c in &rest[..digits] {
        value = value * 10 + (c - b'0' as u16) as u64;
    }
    if value != pid as u64 {
        return None;
    }
    let key: &[u16] = &ENGTYPE;
    let pos = (0..=rest.len().checked_sub(key.len())?)
        .rev()
        .find(|&i| &rest[i..i + key.len()] == key)?;
    let engine = &rest[pos + key.len()..];
    if engine.is_empty() {
        None
    } else {
        Some(engine)
    }
}

/// `"engtype_"` as UTF-16.
const ENGTYPE: [u16; 8] = {
    let b = b"engtype_";
    let mut w = [0u16; 8];
    let mut i = 0;
    while i < 8 {
        w[i] = b[i] as u16;
        i += 1;
    }
    w
};

fn classify_engine(t: &[u16]) -> EngineKind {
    if eq_ascii_ignore_case(t, b"VideoEncode") {
        EngineKind::VideoEncode
    } else if eq_ascii_ignore_case(t, b"3D") {
        EngineKind::D3d
    } else if eq_ascii_ignore_case(t, b"VideoProcessing") {
        EngineKind::VideoProcessing
    } else if eq_ascii_ignore_case(t, b"Copy") {
        EngineKind::Copy
    } else {
        EngineKind::Other
    }
}

fn is_ascii_digit(c: u16) -> bool {
    (b'0' as u16..=b'9' as u16).contains(&c)
}

fn strip_ascii_prefix<'a>(s: &'a [u16], prefix: &[u8]) -> Option<&'a [u16]> {
    if s.len() < prefix.len() || !eq_ascii_ignore_case(&s[..prefix.len()], prefix) {
        return None;
    }
    Some(&s[prefix.len()..])
}

fn eq_ascii_ignore_case(s: &[u16], ascii: &[u8]) -> bool {
    s.len() == ascii.len()
        && s.iter()
            .zip(ascii)
            .all(|(&c, &a)| u8::try_from(c).is_ok_and(|c| c.eq_ignore_ascii_case(&a)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn engine_of(name: &str, pid: u32) -> Option<String> {
        parse_engine_instance(&w(name), pid).map(String::from_utf16_lossy)
    }

    #[test]
    fn instance_name_parsing() {
        let n = "pid_1234_luid_0x00000000_0x0000D2A6_phys_0_eng_5_engtype_VideoEncode";
        assert_eq!(engine_of(n, 1234).as_deref(), Some("VideoEncode"));
        // Exact pid match.
        assert_eq!(engine_of(n, 123), None);
        assert_eq!(engine_of(n, 12345), None);
        assert_eq!(
            engine_of("pid_123_luid_0x0_0x1_phys_0_eng_0_engtype_3D", 12),
            None
        );
        assert_eq!(
            engine_of("pid_12_luid_0x0_0x1_phys_0_eng_0_engtype_3D", 12).as_deref(),
            Some("3D")
        );
        // Engine types with an index suffix and the last engtype_ wins.
        assert_eq!(
            engine_of("pid_7_luid_0x0_0x1_phys_0_eng_3_engtype_Compute_0", 7).as_deref(),
            Some("Compute_0")
        );
        assert_eq!(
            engine_of("pid_7_engtype_x_engtype_Copy", 7).as_deref(),
            Some("Copy")
        );
        // Odd names.
        for odd in [
            "",
            "pid_",
            "pid_7",
            "pid_7_",
            "pid__engtype_3D",
            "pid_7x_engtype_3D",
            "pid_7_luid_0x0_0x1_phys_0_eng_0",
            "pid_7_luid_0x0_0x1_phys_0_eng_0_engtype_",
            "_Total",
            "luid_0x0_pid_7_engtype_3D",
            "pid_99999999999999999999_engtype_3D",
            "pid_\u{1F3AE}_engtype_3D",
        ] {
            assert_eq!(engine_of(odd, 7), None, "{odd:?}");
        }
        // Max pid.
        assert_eq!(
            engine_of("pid_4294967295_engtype_Copy", u32::MAX).as_deref(),
            Some("Copy")
        );
        assert_eq!(engine_of("pid_4294967296_engtype_Copy", 0), None);
    }

    #[test]
    fn engine_classification() {
        assert_eq!(classify_engine(&w("VideoEncode")), EngineKind::VideoEncode);
        assert_eq!(classify_engine(&w("3D")), EngineKind::D3d);
        assert_eq!(classify_engine(&w("3d")), EngineKind::D3d);
        assert_eq!(
            classify_engine(&w("VideoProcessing")),
            EngineKind::VideoProcessing
        );
        assert_eq!(classify_engine(&w("Copy")), EngineKind::Copy);
        assert_eq!(classify_engine(&w("VideoDecode")), EngineKind::Other);
        assert_eq!(classify_engine(&w("Copy ")), EngineKind::Other);
        assert_eq!(classify_engine(&w("")), EngineKind::Other);
    }

    #[test]
    fn cpu_percent_arithmetic() {
        // Half a core over one second on 8 processors.
        let (core, total) = cpu_percent(5_000_000, 10_000_000, 8);
        assert!((core - 50.0).abs() < 1e-4);
        assert!((total - 6.25).abs() < 1e-4);
        // Two full cores.
        let (core, total) = cpu_percent(20_000_000, 10_000_000, 4);
        assert!((core - 200.0).abs() < 1e-4);
        assert!((total - 50.0).abs() < 1e-4);
        // Zero-length and negative intervals.
        assert_eq!(cpu_percent(1_000, 0, 8), (0.0, 0.0));
        assert_eq!(cpu_percent(1_000, -5, 8), (0.0, 0.0));
        // Zero processors never divides by zero.
        assert_eq!(cpu_percent(10_000_000, 10_000_000, 0), (100.0, 100.0));
        assert_eq!(cpu_percent(0, 10_000_000, 8), (0.0, 0.0));
    }

    #[test]
    fn working_set_max_choice() {
        assert_eq!(working_set_max_for(128 << 20, 1 << 30), 1 << 30);
        assert_eq!(working_set_max_for(128 << 20, 128 << 20), 192 << 20);
        assert_eq!(working_set_max_for(128 << 20, 1 << 20), 192 << 20);
        assert_eq!(working_set_max_for(u64::MAX, 0), u64::MAX);
    }

    #[test]
    fn processor_count() {
        let n = logical_processor_count();
        println!("{n} logical processors");
        assert!(n >= 1);
    }

    #[test]
    fn samplers_are_send() {
        fn check<T: Send>() {}
        check::<ProcessSampler>();
        check::<GpuSampler>();
    }

    #[test]
    fn gpu_sampler_new_is_lazy() {
        let s = GpuSampler::new(1);
        assert!(matches!(s.state, GpuState::Idle));
        assert!(s.engine_types().is_empty());
    }

    #[test]
    fn gpu_sampler_failed_state_returns_zeros_until_retry() {
        let mut s = GpuSampler::new(1);
        s.fail();
        let GpuState::Failed { retry_at } = s.state else {
            panic!("not failed");
        };
        assert!(retry_at >= Instant::now() + GPU_RETRY - Duration::from_secs(1));
        for _ in 0..3 {
            assert_eq!(s.sample().unwrap(), GpuSample::default());
            assert!(matches!(s.state, GpuState::Failed { .. }));
        }
    }

    // ---- hardware tests ------------------------------------------------------------------------

    use std::hint::black_box;
    use std::sync::{Mutex, MutexGuard};

    /// Serialises the hardware tests of this module: they measure or change process-wide state.
    fn hw_lock() -> MutexGuard<'static, ()> {
        static LOCK: Mutex<()> = Mutex::new(());
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    const MIB: u64 = 1 << 20;

    #[test]
    #[ignore = "hardware"]
    fn hw_process_sampler() {
        let _g = hw_lock();
        let mut s = ProcessSampler::new();
        let first = s.sample();
        println!("first: {first:?}");
        assert_eq!(first.cpu_core_percent, 0.0);
        assert!(first.working_set_bytes > 0 && first.private_bytes > 0);

        std::thread::spawn(|| {
            let end = Instant::now() + Duration::from_millis(500);
            let mut x = 1u64;
            while Instant::now() < end {
                for _ in 0..1000 {
                    x = black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1));
                }
            }
            black_box(x);
        })
        .join()
        .unwrap();
        let busy = s.sample();
        println!(
            "busy 500 ms: core {:.1} %, total {:.2} %",
            busy.cpu_core_percent, busy.cpu_total_percent
        );
        assert!((60.0..140.0).contains(&busy.cpu_core_percent), "{busy:?}");
        let n = logical_processor_count() as f32;
        assert!((busy.cpu_total_percent - busy.cpu_core_percent / n).abs() < 0.01);

        std::thread::sleep(Duration::from_millis(500));
        let idle = s.sample();
        println!(
            "idle 500 ms: core {:.1} %, total {:.2} %",
            idle.cpu_core_percent, idle.cpu_total_percent
        );
        assert!(idle.cpu_core_percent < 20.0, "{idle:?}");

        let before = s.sample();
        let v = vec![1u8; (64 * MIB) as usize];
        black_box(&v);
        let after = s.sample();
        println!(
            "64 MiB touched: private {:.1} -> {:.1} MiB, working set {:.1} -> {:.1} MiB",
            before.private_bytes as f64 / MIB as f64,
            after.private_bytes as f64 / MIB as f64,
            before.working_set_bytes as f64 / MIB as f64,
            after.working_set_bytes as f64 / MIB as f64
        );
        assert!(after.private_bytes >= before.private_bytes + 60 * MIB);
        drop(v);
    }

    #[test]
    #[ignore = "hardware"]
    fn hw_min_working_set() {
        use windows::Win32::System::Memory::QUOTA_LIMITS_HARDWS_MIN_DISABLE;

        let _g = hw_lock();
        let original = working_set_limits().expect("read limits");
        println!("original limits: {original:?}");
        let v = vec![1u8; (200 * MIB) as usize];
        black_box(&v);
        let result = set_min_working_set(128 * MIB);
        // Restore a small soft minimum whatever happened.
        // SAFETY: the pseudo handle is always valid; the original limits were accepted by Windows.
        let restored = unsafe {
            SetProcessWorkingSetSizeEx(
                GetCurrentProcess(),
                original.min_bytes as usize,
                original.max_bytes as usize,
                QUOTA_LIMITS_HARDWS_MIN_DISABLE | QUOTA_LIMITS_HARDWS_MAX_DISABLE,
            )
        };
        let after_restore = working_set_limits();
        println!("restore: {restored:?}, limits now {after_restore:?}");
        drop(v);
        match result {
            Ok(l) => {
                println!(
                    "hard minimum accepted: {l:?} (min {} MiB, max {} MiB)",
                    l.min_bytes / MIB,
                    l.max_bytes / MIB
                );
                assert!(l.hard_min);
                assert!(l.min_bytes >= 128 * MIB);
                assert!(l.max_bytes > l.min_bytes);
            }
            Err(e) => panic!(
                "set_min_working_set refused: {e} (hresult {:?})",
                e.hresult()
            ),
        }
        restored.expect("restore soft minimum");
        assert!(!after_restore.expect("read back").hard_min);
        // Calling twice is fine.
        let again = set_min_working_set(16 * MIB).expect("second call");
        println!("16 MiB hard minimum: {again:?}");
        // SAFETY: as above.
        unsafe {
            SetProcessWorkingSetSizeEx(
                GetCurrentProcess(),
                original.min_bytes as usize,
                original.max_bytes as usize,
                QUOTA_LIMITS_HARDWS_MIN_DISABLE | QUOTA_LIMITS_HARDWS_MAX_DISABLE,
            )
        }
        .expect("restore soft minimum");
    }

    #[test]
    #[ignore = "hardware"]
    fn hw_priority_and_power_throttling() {
        use windows::Win32::System::Threading::{
            GetPriorityClass, GetProcessInformation, GetThreadPriority, NORMAL_PRIORITY_CLASS,
        };

        let _g = hw_lock();
        for _ in 0..2 {
            set_process_below_normal().expect("below normal");
        }
        // SAFETY: the pseudo handle is always valid.
        let class = unsafe { GetPriorityClass(GetCurrentProcess()) };
        println!("priority class {class:#x}");
        assert_eq!(class, BELOW_NORMAL_PRIORITY_CLASS.0);

        for _ in 0..2 {
            disable_power_throttling().expect("power throttling off");
        }
        let mut state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ..Default::default()
        };
        // SAFETY: `state` is writable, versioned and of the size passed.
        unsafe {
            GetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                (&raw mut state).cast(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            )
        }
        .expect("GetProcessInformation(ProcessPowerThrottling)");
        println!(
            "power throttling: version {} control {:#x} state {:#x}",
            state.Version, state.ControlMask, state.StateMask
        );
        assert_ne!(
            state.ControlMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            0
        );
        assert_eq!(
            state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            0
        );

        for (p, expected) in [
            (ThreadPriority::AboveNormal, 1),
            (ThreadPriority::Highest, 2),
            (ThreadPriority::Highest, 2),
            (ThreadPriority::Normal, 0),
        ] {
            set_current_thread_priority(p).expect("thread priority");
            // SAFETY: the pseudo handle is always valid.
            let got = unsafe { GetThreadPriority(GetCurrentThread()) };
            println!("{p:?}: GetThreadPriority = {got}");
            assert_eq!(got, expected);
        }
        set_current_thread_name("yoink perf test");
        set_current_thread_name("");

        // SAFETY: the pseudo handle is always valid.
        unsafe { SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS) }
            .expect("restore normal priority");
    }

    #[test]
    #[ignore = "hardware"]
    fn hw_gpu_sampler() {
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_BIND_RENDER_TARGET, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
            ID3D11RenderTargetView, ID3D11Texture2D,
        };
        use windows::Win32::Graphics::Dxgi::Common::{
            DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
        };

        let _g = hw_lock();
        let pid = std::process::id();
        let mut g = GpuSampler::new(pid);
        // Created before this process has touched the GPU: instances must appear later.
        let s0 = g.sample().expect("first sample");
        println!("first sample (before any GPU work): {s0:?}");
        assert_eq!(s0, GpuSample::default());

        let dev = crate::GpuDevice::for_monitor(None).expect("device");
        println!("adapter {}", dev.adapter_name);
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 4096,
            Height: 4096,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut src: Option<ID3D11Texture2D> = None;
        let mut dst: Option<ID3D11Texture2D> = None;
        let mut rtv: Option<ID3D11RenderTargetView> = None;
        // SAFETY: `desc` is valid and outlives the calls; out-pointers point to local Options.
        unsafe {
            dev.device
                .CreateTexture2D(&desc, None, Some(&mut src))
                .expect("texture");
            dev.device
                .CreateTexture2D(&desc, None, Some(&mut dst))
                .expect("texture");
            dev.device
                .CreateRenderTargetView(src.as_ref().unwrap(), None, Some(&mut rtv))
                .expect("rtv");
        }
        let (src, dst, rtv) = (src.unwrap(), dst.unwrap(), rtv.unwrap());

        let mut samples = Vec::new();
        let start = Instant::now();
        let mut next = start + Duration::from_secs(1);
        let mut i = 0u32;
        while samples.len() < 4 {
            let c = (i % 256) as f32 / 255.0;
            // SAFETY: all resources belong to `dev` and are alive.
            unsafe {
                dev.context
                    .ClearRenderTargetView(&rtv, &[c, 0.5, 1.0 - c, 1.0]);
                dev.context.CopyResource(&dst, &src);
                dev.context.Flush();
            }
            i += 1;
            if Instant::now() >= next {
                let s = g.sample().expect("sample");
                println!(
                    "t={:.1}s iterations={i} {s:?} engines {:?}",
                    start.elapsed().as_secs_f32(),
                    g.engine_types()
                );
                samples.push(s);
                next += Duration::from_secs(1);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let engines = g
            .items()
            .iter()
            // SAFETY: names point into the sampler's buffer from the last read.
            .filter(|it| parse_engine_instance(unsafe { wide_cstr(it.szName.0) }, pid).is_some())
            .count()
            .max(1);
        println!(
            "{engines} engine instances for pid {pid}; engine types: {:?}",
            g.engine_types()
        );
        let limit = 100.0 * engines as f32;
        for s in &samples {
            for v in [
                s.video_encode_percent,
                s.d3d_percent,
                s.video_processing_percent,
                s.copy_percent,
            ] {
                assert!((0.0..=limit).contains(&v), "{s:?}");
            }
        }
        assert!(samples.iter().any(|s| s.d3d_percent > 0.0), "{samples:?}");

        // Cost of one sample once warm.
        let t = Instant::now();
        for _ in 0..200 {
            black_box(g.sample().expect("sample"));
        }
        let per = t.elapsed() / 200;
        println!(
            "GpuSampler::sample costs {:.1} us on average",
            per.as_secs_f64() * 1e6
        );
        let mut p = ProcessSampler::new();
        let t = Instant::now();
        for _ in 0..200 {
            black_box(p.sample());
        }
        println!(
            "ProcessSampler::sample costs {:.2} us on average",
            (t.elapsed() / 200).as_secs_f64() * 1e6
        );
        drop(g);
    }
}
