// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The Windows Graphics Capture session and the latest-frame slot its callback fills.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::time::{Duration, Instant};

use windows::Foundation::{AsyncStatus, TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureAccess,
    GraphicsCaptureAccessKind, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11Device, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{IInspectable, Interface};
use yoink_media::Hns;
use yoink_win::QpcClock;

use crate::error::{CaptureError, Ctx};
use crate::latest::{LatestFrames, Stamped, Take};
use crate::{CaptureTarget, MinUpdateInterval};

/// Buffers in the WGC frame pool: the latest-frame slot holds up to two frames (see
/// `latest.rs`), and WGC always needs one free buffer to write the next frame into.
const POOL_BUFFERS: i32 = 3;

/// The WinRT `IDirect3DDevice` wrapping the shared D3D11 device.
#[derive(Clone)]
pub(crate) struct WinRtDevice(pub(crate) IDirect3DDevice);

// SAFETY: the WinRT Direct3D device returned by `CreateDirect3D11DeviceFromDXGIDevice` is agile
// (free-threaded) and wraps a free-threaded, multithread-protected D3D11 device.
unsafe impl Send for WinRtDevice {}
// SAFETY: as above; all its methods may be called from any thread.
unsafe impl Sync for WinRtDevice {}

impl WinRtDevice {
    pub(crate) fn new(device: &ID3D11Device) -> Result<Self, CaptureError> {
        let dxgi: IDXGIDevice = device.cast().ctx("ID3D11Device as IDXGIDevice")?;
        // SAFETY: `dxgi` is a live DXGI device.
        let insp = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .ctx("CreateDirect3D11DeviceFromDXGIDevice")?;
        Ok(Self(insp.cast().ctx("IInspectable as IDirect3DDevice")?))
    }
}

/// A captured frame waiting in the latest-frame slot. Dropping it closes the WGC frame, which
/// returns its buffer to the pool.
pub(crate) struct PendingFrame {
    frame: Direct3D11CaptureFrame,
    pub(crate) texture: ID3D11Texture2D,
    /// `SystemRelativeTime` on the pipeline clock.
    pub(crate) time: Hns,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: DXGI_FORMAT,
}

impl Drop for PendingFrame {
    fn drop(&mut self) {
        let _ = self.frame.Close();
    }
}

impl Stamped for PendingFrame {
    fn time(&self) -> Hns {
        self.time
    }
}

pub(crate) struct Latest {
    frames: LatestFrames<PendingFrame>,
    pool_size: SizeInt32,
}

/// State shared between the WGC callback thread and the video thread.
pub(crate) struct Shared {
    latest: Mutex<Latest>,
    /// First frame timestamp not usable at the upcoming tick (set by the video thread).
    boundary: AtomicI64,
    pub(crate) arrived: AtomicU64,
    pub(crate) closed: AtomicBool,
    /// DXGI format frames must have to be stored (`DXGI_FORMAT.0`).
    expected_format: AtomicI32,
    /// Incremented whenever the pool's buffers are replaced (`Recreate`, new pool); textures and
    /// views cached against older generations are stale.
    pub(crate) generation: AtomicU64,
    pub(crate) dropped_size: AtomicU64,
    pub(crate) dropped_format: AtomicU64,
    /// Frames replaced in the latest-frame slot before the video thread took them.
    pub(crate) replaced_unread: AtomicU64,
    /// Largest `arrival - SystemRelativeTime` seen (how old a frame is when it arrives).
    pub(crate) max_age: AtomicI64,
    /// Smallest `arrival - SystemRelativeTime` seen (negative: stamped in the future).
    pub(crate) min_age: AtomicI64,
    device: WinRtDevice,
    clock: QpcClock,
}

impl Shared {
    pub(crate) fn new(device: WinRtDevice, clock: QpcClock, format: DXGI_FORMAT) -> Arc<Self> {
        Arc::new(Self {
            latest: Mutex::new(Latest {
                frames: LatestFrames::new(),
                pool_size: SizeInt32::default(),
            }),
            boundary: AtomicI64::new(Hns::MAX),
            arrived: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            expected_format: AtomicI32::new(format.0),
            generation: AtomicU64::new(0),
            dropped_size: AtomicU64::new(0),
            dropped_format: AtomicU64::new(0),
            replaced_unread: AtomicU64::new(0),
            max_age: AtomicI64::new(i64::MIN),
            min_age: AtomicI64::new(i64::MAX),
            device,
            clock,
        })
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Latest> {
        // A panic while holding the lock cannot leave `Latest` inconsistent (it is two plain
        // fields), so poisoning is ignored.
        self.latest.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn expected_format(&self) -> DXGI_FORMAT {
        DXGI_FORMAT(self.expected_format.load(Ordering::Acquire))
    }

    /// Sets the first timestamp that is not usable at the upcoming tick.
    pub(crate) fn set_boundary(&self, t: Hns) {
        self.boundary.store(t, Ordering::Release);
    }

    /// True if a frame usable for the slot at `slot_time` is waiting.
    pub(crate) fn has_usable(&self, slot_time: Hns, interval: Hns) -> bool {
        self.lock().frames.has_usable(slot_time, interval)
    }

    /// Sets the format frames must have, without touching a pool (no session is running).
    pub(crate) fn set_expected_format(&self, format: DXGI_FORMAT) {
        self.expected_format.store(format.0, Ordering::Release);
    }

    /// Takes the newest frame usable for the slot at `slot_time`.
    pub(crate) fn take(&self, slot_time: Hns, interval: Hns) -> Take<PendingFrame> {
        let (t, dropped) = self.lock().frames.take(slot_time, interval);
        if dropped > 0 {
            self.replaced_unread.fetch_add(dropped, Ordering::Relaxed);
        }
        t
    }

    /// FrameArrived handler body. Only stores the frame; no conversion, no allocation of our own.
    fn on_frame_arrived(&self, pool: &Direct3D11CaptureFramePool) {
        let Ok(frame) = pool.TryGetNextFrame() else {
            return;
        };
        let Some(pending) = self.describe(frame) else {
            return;
        };
        let mut l = self.lock();
        let size = SizeInt32 {
            Width: pending.width as i32,
            Height: pending.height as i32,
        };
        if size != l.pool_size {
            // The source changed size: resize the pool and drop this frame (its buffer has the
            // old size). Frames at the new size follow.
            l.pool_size = size;
            l.frames.clear();
            drop(pending);
            self.dropped_size.fetch_add(1, Ordering::Relaxed);
            let fmt = format_to_winrt(self.expected_format());
            if let Err(e) = pool.Recreate(&self.device.0, fmt, POOL_BUFFERS, size) {
                log::warn!("Direct3D11CaptureFramePool::Recreate failed: {e}");
            }
            self.generation.fetch_add(1, Ordering::AcqRel);
            return;
        }
        if pending.format != self.expected_format() {
            // HDR was toggled a moment ago; this buffer is in the old format.
            self.dropped_format.fetch_add(1, Ordering::Relaxed);
            return;
        }
        self.arrived.fetch_add(1, Ordering::Relaxed);
        let age = self.clock.now() - pending.time;
        self.max_age.fetch_max(age, Ordering::Relaxed);
        self.min_age.fetch_min(age, Ordering::Relaxed);
        // Replacing closes the unread frame it displaces (PendingFrame::drop).
        if l.frames
            .store(pending, self.boundary.load(Ordering::Acquire))
        {
            self.replaced_unread.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn describe(&self, frame: Direct3D11CaptureFrame) -> Option<PendingFrame> {
        let time = frame.SystemRelativeTime().ok()?.duration;
        let size = frame.ContentSize().ok()?;
        let surface = frame.Surface().ok()?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast().ok()?;
        // SAFETY: `access` is a live interface of the frame's surface.
        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }.ok()?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `texture` is live; `desc` is a valid out-pointer.
        unsafe { texture.GetDesc(&mut desc) };
        Some(PendingFrame {
            frame,
            texture,
            time: self.clock.boot_hns_to_hns(time),
            width: size.Width.max(0) as u32,
            height: size.Height.max(0) as u32,
            format: desc.Format,
        })
    }

    /// Switches the pool to `format` (HDR toggled). Frames already captured in the old format are
    /// dropped by the handler.
    pub(crate) fn set_format(&self, pool: &Direct3D11CaptureFramePool, format: DXGI_FORMAT) {
        let mut l = self.lock();
        self.expected_format.store(format.0, Ordering::Release);
        l.frames.clear();
        let size = l.pool_size;
        if let Err(e) = pool.Recreate(&self.device.0, format_to_winrt(format), POOL_BUFFERS, size) {
            log::warn!("Direct3D11CaptureFramePool::Recreate (format) failed: {e}");
        }
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// Drops any frame waiting in the latest-frame slot (the session that made it is gone).
    pub(crate) fn clear_frames(&self) {
        self.lock().frames.clear();
    }

    fn reset_for_new_pool(&self, size: SizeInt32) {
        let mut l = self.lock();
        l.frames.clear();
        l.pool_size = size;
        self.closed.store(false, Ordering::Release);
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

pub(crate) fn format_to_winrt(f: DXGI_FORMAT) -> DirectXPixelFormat {
    if f == DXGI_FORMAT_R16G16B16A16_FLOAT {
        DirectXPixelFormat::R16G16B16A16Float
    } else {
        DirectXPixelFormat::B8G8R8A8UIntNormalized
    }
}

/// Pool format for the given HDR state.
pub(crate) fn pool_format(hdr: bool, tonemap: bool) -> DXGI_FORMAT {
    if hdr && tonemap {
        DXGI_FORMAT_R16G16B16A16_FLOAT
    } else {
        DXGI_FORMAT_B8G8R8A8_UNORM
    }
}

/// One capture item with its pool and session. Dropping it stops the capture.
pub(crate) struct Session {
    item: GraphicsCaptureItem,
    pub(crate) pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    frame_token: i64,
    closed_token: Option<i64>,
}

impl Session {
    pub(crate) fn start(
        shared: &Arc<Shared>,
        target: CaptureTarget,
        cursor: bool,
        min_interval: Option<Hns>,
    ) -> Result<Self, CaptureError> {
        request_borderless_access_once();
        let item = create_item(target)?;
        let size = item.Size().ctx("GraphicsCaptureItem::Size")?;
        shared.reset_for_new_pool(size);
        let fmt = format_to_winrt(shared.expected_format());
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &shared.device.0,
            fmt,
            POOL_BUFFERS,
            size,
        )
        .ctx("Direct3D11CaptureFramePool::CreateFreeThreaded")?;

        let s = Arc::clone(shared);
        let handler =
            TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |sender, _| {
                if let Some(pool) = sender.as_ref() {
                    s.on_frame_arrived(pool);
                }
                Ok(())
            });
        let frame_token = pool
            .FrameArrived(&handler)
            .ctx("Direct3D11CaptureFramePool::FrameArrived")?;

        let s = Arc::clone(shared);
        let closed = TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
            s.closed.store(true, Ordering::Release);
            Ok(())
        });
        let closed_token = match item.Closed(&closed) {
            Ok(t) => Some(t),
            Err(e) => {
                log::warn!("GraphicsCaptureItem::Closed registration failed: {e}");
                None
            }
        };

        let session = pool
            .CreateCaptureSession(&item)
            .ctx("Direct3D11CaptureFramePool::CreateCaptureSession")?;
        let me = Self {
            item,
            pool,
            session,
            frame_token,
            closed_token,
        };
        best_effort(&BORDER_LOGGED, "IsBorderRequired", || {
            me.session.SetIsBorderRequired(false)
        });
        me.set_cursor(cursor);
        if let Some(iv) = min_interval {
            best_effort(&INTERVAL_LOGGED, "MinUpdateInterval", || {
                me.session.SetMinUpdateInterval(TimeSpan { duration: iv })
            });
        }
        me.session
            .StartCapture()
            .ctx("GraphicsCaptureSession::StartCapture")?;
        Ok(me)
    }

    pub(crate) fn set_cursor(&self, visible: bool) {
        best_effort(&CURSOR_LOGGED, "IsCursorCaptureEnabled", || {
            self.session.SetIsCursorCaptureEnabled(visible)
        });
    }

    pub(crate) fn source_size(&self) -> (u32, u32) {
        match self.item.Size() {
            Ok(s) => (s.Width.max(0) as u32, s.Height.max(0) as u32),
            Err(_) => (0, 0),
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.RemoveFrameArrived(self.frame_token);
        let _ = self.pool.Close();
        if let Some(t) = self.closed_token {
            let _ = self.item.RemoveClosed(t);
        }
    }
}

static BORDER_LOGGED: AtomicBool = AtomicBool::new(false);
static CURSOR_LOGGED: AtomicBool = AtomicBool::new(false);
static INTERVAL_LOGGED: AtomicBool = AtomicBool::new(false);

fn best_effort(logged: &AtomicBool, what: &str, f: impl FnOnce() -> windows::core::Result<()>) {
    if let Err(e) = f()
        && !logged.swap(true, Ordering::Relaxed)
    {
        log::warn!("GraphicsCaptureSession::{what} could not be set (ignored): {e}");
    }
}

/// Converts the [`MinUpdateInterval`] mode into the value written to the session.
pub(crate) fn min_interval_value(mode: MinUpdateInterval, fps: u32) -> Option<Hns> {
    let iv = yoink_media::HNS_PER_SEC / fps.max(1) as Hns;
    match mode {
        MinUpdateInterval::Half => Some(iv / 2),
        MinUpdateInterval::Full => Some(iv),
        MinUpdateInterval::Unset => None,
    }
}

fn create_item(target: CaptureTarget) -> Result<GraphicsCaptureItem, CaptureError> {
    let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .ctx("GraphicsCaptureItem factory")?;
    match target {
        CaptureTarget::Monitor(m) => {
            // SAFETY: `interop` is live; an invalid HMONITOR makes the call fail, not crash.
            unsafe { interop.CreateForMonitor(HMONITOR(m as *mut _)) }
                .ctx("IGraphicsCaptureItemInterop::CreateForMonitor")
        }
        CaptureTarget::Window(w) => {
            // SAFETY: `interop` is live; an invalid HWND makes the call fail, not crash.
            unsafe { interop.CreateForWindow(HWND(w as *mut _)) }
                .ctx("IGraphicsCaptureItemInterop::CreateForWindow")
        }
    }
}

/// Asks once per process for borderless capture access. Waits at most 250 ms: on a desktop app
/// the request completes at once (no prompt); if it does not, start-up continues and the yellow
/// border is merely possible.
fn request_borderless_access_once() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let op = match GraphicsCaptureAccess::RequestAccessAsync(
            GraphicsCaptureAccessKind::Borderless,
        ) {
            Ok(op) => op,
            Err(e) => {
                log::info!("GraphicsCaptureAccess::RequestAccessAsync(Borderless) failed: {e}");
                return;
            }
        };
        let deadline = Instant::now() + Duration::from_millis(250);
        loop {
            match op.Status() {
                Ok(AsyncStatus::Started) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(AsyncStatus::Completed) => {
                    match op.GetResults() {
                        Ok(s) => log::info!("borderless capture access: {}", s.0),
                        Err(e) => log::info!("borderless capture access result: {e}"),
                    }
                    return;
                }
                Ok(s) => {
                    log::info!("borderless capture access request status {}", s.0);
                    return;
                }
                Err(e) => {
                    log::info!("borderless capture access status failed: {e}");
                    return;
                }
            }
        }
    });
}

/// True if Windows Graphics Capture is available.
pub(crate) fn is_supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

/// Keeps the process's multithreaded apartment alive for the rest of the process, once.
///
/// windows-rs caches WinRT activation factories (`GraphicsCaptureSession`,
/// `Direct3D11CaptureFramePool`, `GraphicsCaptureItem`, ...) in process-wide statics. If every MTA
/// thread uninitializes COM (or exits) and a later thread initializes it again, those cached
/// pointers dangle and the next static WinRT call crashes. Measured: a `FrameSource` created on a
/// second thread after the first MTA thread exited died with an access violation in
/// `GraphicsCaptureSession::IsSupported`. Pinning the MTA with `CoIncrementMTAUsage` makes a
/// capture restart on a fresh thread safe.
pub(crate) fn pin_mta_once() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: plain call; the returned cookie is deliberately never passed to
        // CoDecrementMTAUsage, so the MTA lives as long as the process.
        match unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() } {
            Ok(_cookie) => {}
            Err(e) => log::warn!("CoIncrementMTAUsage failed: {e}"),
        }
    });
}
