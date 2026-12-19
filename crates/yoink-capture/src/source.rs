// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! [`FrameSource`]: the WGC session, frame-to-slot selection and the NV12 slot pool.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::IsWindow;
use yoink_media::{HNS_PER_SEC, Hns};
use yoink_win::{GpuDevice, QpcClock};

use crate::convert::Converter;
use crate::display::{DisplayProbe, DisplayState};
use crate::error::{CaptureError, is_device_lost};
use crate::geometry::output_size;
use crate::latest::Take;
use crate::slots::{Release, SlotPool};
use crate::tonemap::TonemapParams;
use crate::wgc::{Session, Shared, WinRtDevice, min_interval_value, pool_format};
use crate::{CaptureConfig, CaptureStats, CaptureTarget, MinUpdateInterval, SlotFrame};

/// How often the HDR state and device health are re-read.
const CHECK_INTERVAL: Hns = HNS_PER_SEC;

/// Captures a monitor or window and hands out one NV12 texture per frame-clock slot.
///
/// Created on any thread with COM initialized (MTA); `Send`, so it can move to the video thread.
/// All methods are called from one thread at a time. WGC's own callback thread only stores the
/// newest frame; conversion happens in [`frame_for_slot`](Self::frame_for_slot).
pub struct FrameSource {
    device: ID3D11Device,
    clock: Arc<QpcClock>,
    shared: Arc<Shared>,
    session: Option<Session>,
    target: CaptureTarget,
    cursor: bool,
    hdr_tonemap: bool,
    min_interval: Option<Hns>,
    converter: Converter,
    slots: SlotPool,
    out: (u32, u32),
    source_size: (u32, u32),
    display: DisplayProbe,
    display_state: DisplayState,
    next_check: Hns,
    error: Option<CaptureError>,
    /// The session was let go on purpose ([`suspend`](Self::suspend)); the last picture repeats.
    suspended: bool,
    used: u64,
    repeated: u64,
    starved: u64,
    too_new: u64,
}

impl FrameSource {
    /// Starts capturing `cfg.target`. The output size is fixed here from the source size and
    /// `cfg.max_height`, and stays for the life of the source (also across [`retarget`]).
    ///
    /// [`retarget`]: Self::retarget
    pub fn new(
        gpu: &GpuDevice,
        clock: Arc<QpcClock>,
        cfg: &CaptureConfig,
    ) -> Result<Self, CaptureError> {
        Self::with_min_update_interval(gpu, clock, cfg, MinUpdateInterval::Half)
    }

    /// Test hook for the probe: like [`new`](Self::new) but with a chosen `MinUpdateInterval`
    /// policy. The product always uses [`MinUpdateInterval::Half`].
    #[doc(hidden)]
    pub fn with_min_update_interval(
        gpu: &GpuDevice,
        clock: Arc<QpcClock>,
        cfg: &CaptureConfig,
        min_interval: MinUpdateInterval,
    ) -> Result<Self, CaptureError> {
        if cfg.fps == 0 || cfg.fps > 1000 {
            return Err(CaptureError::InvalidConfig("fps must be 1..=1000"));
        }
        if cfg.max_height == Some(0) {
            return Err(CaptureError::InvalidConfig("max_height must be positive"));
        }
        crate::wgc::pin_mta_once();
        if !crate::wgc::is_supported() {
            return Err(CaptureError::Unsupported(
                "Windows Graphics Capture is not available",
            ));
        }
        let winrt_device = WinRtDevice::new(&gpu.device)?;
        let mut display = DisplayProbe::new();
        let display_state = display.query(monitor_of(cfg.target));
        let format = pool_format(display_state.hdr, cfg.hdr_tonemap);
        log::info!(
            "capture display: hdr {} sdr white {:.0} nits peak {:.0} nits",
            display_state.hdr,
            display_state.sdr_white_nits,
            display_state.peak_nits
        );
        let shared = Shared::new(winrt_device, *clock, format);
        let min_interval = min_interval_value(min_interval, cfg.fps);
        let session = Session::start(&shared, cfg.target, cfg.cursor, min_interval)?;
        let source_size = session.source_size();
        let out = output_size(source_size.0, source_size.1, cfg.max_height);
        let mut converter = Converter::new(&gpu.device, &gpu.context, out)?;
        converter.prepare_sdr(source_size)?;
        if format == DXGI_FORMAT_R16G16B16A16_FLOAT {
            converter.prepare_hdr()?;
        }
        log::info!(
            "capture started: source {}x{} output {}x{} fps {} min update interval {:?} hns",
            source_size.0,
            source_size.1,
            out.0,
            out.1,
            cfg.fps,
            min_interval
        );
        let next_check = clock.now() + CHECK_INTERVAL;
        Ok(Self {
            device: gpu.device.clone(),
            clock,
            shared,
            session: Some(session),
            target: cfg.target,
            cursor: cfg.cursor,
            hdr_tonemap: cfg.hdr_tonemap,
            min_interval,
            converter,
            slots: SlotPool::new(),
            out,
            source_size,
            display,
            display_state,
            next_check,
            error: None,
            suspended: false,
            used: 0,
            repeated: 0,
            starved: 0,
            too_new: 0,
        })
    }

    /// Size of every NV12 texture this source hands out.
    pub fn output_size(&self) -> (u32, u32) {
        self.out
    }

    /// Called once per tick by the video thread. `slot_time` is the nominal time of slot n,
    /// `interval` the slot length. Hands out one reference to the returned token (see the token
    /// rule on [`release`](Self::release)).
    ///
    /// The newest captured frame is used if its timestamp is before `slot_time + interval / 2`;
    /// otherwise, or if nothing new arrived, the previous slot is handed out again
    /// (`fresh = false`). Before the first frame, a black picture is handed out. Without a
    /// session (after [`suspend`](Self::suspend)) every slot is a repeat.
    pub fn frame_for_slot(
        &mut self,
        slot_time: Hns,
        interval: Hns,
    ) -> Result<SlotFrame<'_>, CaptureError> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        if self.session.is_some() && self.shared.closed.load(Ordering::Acquire) {
            return Err(self.fail(CaptureError::ItemClosed));
        }
        let now = self.clock.now();
        if now >= self.next_check {
            self.next_check = now + CHECK_INTERVAL;
            self.periodic_check()?;
        }
        if self.session.is_none() {
            // Nothing can arrive; a frame a closing session's callback stored late is not used.
            return Ok(self.repeat());
        }

        let interval = interval.max(1);
        // Frames stamped from here on that are not usable at the next tick wait in the second
        // position of the latest-frame slot.
        self.shared
            .set_boundary(slot_time + interval + (interval - interval / 2));
        let Some(slot) = self.slots.free_slot() else {
            // Every slot is in flight or is the repeat source. Leave a usable frame pending.
            if self.shared.has_usable(slot_time, interval) {
                self.starved += 1;
            }
            return Ok(self.repeat());
        };
        let frame = match self.shared.take(slot_time, interval) {
            Take::Frame(f) => f,
            Take::Empty => return Ok(self.repeat()),
            Take::TooNew => {
                self.too_new += 1;
                return Ok(self.repeat());
            }
        };
        let params = TonemapParams::new(
            self.display_state.sdr_white_nits,
            self.display_state.peak_nits,
        );
        let generation = self.shared.generation.load(Ordering::Acquire);
        let r = self.converter.convert(
            &frame.texture,
            frame.format,
            generation,
            (frame.width, frame.height),
            slot,
            params,
        );
        self.source_size = (frame.width, frame.height);
        // The conversion is issued; the WGC buffer goes back to the pool now.
        drop(frame);
        if let Err(e) = r {
            return Err(if e.is_fatal() { self.fail(e) } else { e });
        }
        self.used += 1;
        let token = self.slots.hand_out_fresh(slot);
        Ok(SlotFrame {
            texture: &self.converter.slots[slot],
            token,
            fresh: true,
        })
    }

    fn repeat(&mut self) -> SlotFrame<'_> {
        self.repeated += 1;
        let token = self.slots.hand_out_repeat();
        SlotFrame {
            texture: &self.converter.slots[token as usize],
            token,
            fresh: false,
        }
    }

    fn fail(&mut self, e: CaptureError) -> CaptureError {
        log::warn!("capture failed: {e}");
        self.error = Some(e.clone());
        e
    }

    /// Device health and HDR state, at most once per second.
    fn periodic_check(&mut self) -> Result<(), CaptureError> {
        // SAFETY: `device` is live.
        if let Err(e) = unsafe { self.device.GetDeviceRemovedReason() }
            && is_device_lost(e.code())
        {
            return Err(self.fail(CaptureError::DeviceLost(e.code())));
        }
        if !target_exists(self.target) {
            return Err(self.fail(CaptureError::ItemClosed));
        }
        self.refresh_display_state()
    }

    fn refresh_display_state(&mut self) -> Result<(), CaptureError> {
        let state = self.display.query(monitor_of(self.target));
        if state != self.display_state {
            log::info!(
                "capture display changed: hdr {} sdr white {:.0} nits peak {:.0} nits",
                state.hdr,
                state.sdr_white_nits,
                state.peak_nits
            );
            self.display_state = state;
        }
        let want = pool_format(state.hdr, self.hdr_tonemap);
        if want != self.shared.expected_format() {
            if want == DXGI_FORMAT_R16G16B16A16_FLOAT {
                self.converter.prepare_hdr()?;
            }
            if let Some(s) = &self.session {
                log::info!("capture pool format -> {:?}", want);
                self.shared.set_format(&s.pool, want);
            } else {
                // No pool: the next session starts in this format.
                self.shared.set_expected_format(want);
            }
        }
        Ok(())
    }

    /// Returns one reference to `token`, handed out by an earlier `frame_for_slot`.
    ///
    /// Token rule: every `frame_for_slot` call hands out one reference, fresh or repeat; each is
    /// returned by exactly one `release`. A slot is overwritten only when it has no outstanding
    /// references and is not the current repeat source. Unknown tokens and double releases are
    /// logged and ignored.
    pub fn release(&mut self, token: u32) {
        match self.slots.release(token) {
            Release::Ok => {}
            Release::UnknownToken => log::warn!("release of unknown capture token {token}"),
            Release::NotHeld => log::warn!("release of capture token {token} that is not held"),
        }
    }

    /// Switches to another monitor or window. The output size stays as it is (the new source is
    /// scaled and letterboxed into it), so the encoder and the ring are not disturbed. The last
    /// picture repeats until the new source delivers. Ends a suspension: the new session is
    /// open afterward.
    pub fn retarget(&mut self, target: CaptureTarget) -> Result<(), CaptureError> {
        if matches!(self.error, Some(CaptureError::DeviceLost(_))) {
            return Err(self.error.clone().expect("checked"));
        }
        // Stop the old session first so its callback stops filling the latest-frame slot.
        self.close_session();
        self.suspended = false;
        self.target = target;
        self.open_session()?;
        log::info!(
            "capture retargeted: source {}x{} into {}x{}",
            self.source_size.0,
            self.source_size.1,
            self.out.0,
            self.out.1
        );
        Ok(())
    }

    /// Lets go of the capture: closes the WGC session, its frame pool and item, and keeps
    /// everything else (output size, converter, slots, target, cursor setting). Until
    /// [`resume`](Self::resume) or [`retarget`](Self::retarget), [`frame_for_slot`] hands out
    /// the last picture as a repeat and reports no error for the missing session; the
    /// once-per-second health check still runs. No-op when already suspended.
    ///
    /// [`frame_for_slot`]: Self::frame_for_slot
    pub fn suspend(&mut self) {
        if self.suspended {
            return;
        }
        self.close_session();
        self.suspended = true;
    }

    /// Starts a session on the same target again, with the current cursor setting, display
    /// state and pool format. No-op when a session is open. On failure the source stays
    /// suspended and the call can be repeated.
    pub fn resume(&mut self) -> Result<(), CaptureError> {
        if self.session.is_some() {
            self.suspended = false;
            return Ok(());
        }
        if matches!(self.error, Some(CaptureError::DeviceLost(_))) {
            return Err(self.error.clone().expect("checked"));
        }
        self.open_session()?;
        self.suspended = false;
        Ok(())
    }

    /// True between [`suspend`](Self::suspend) and the next successful
    /// [`resume`](Self::resume) or [`retarget`](Self::retarget).
    pub fn is_suspended(&self) -> bool {
        self.suspended
    }

    /// Drops the session (its `Drop` closes the session, the pool and the item) and empties the
    /// latest-frame slot, so no frame of the old session is handed out after a later start.
    fn close_session(&mut self) {
        self.session = None;
        self.shared.clear_frames();
    }

    /// Starts a session on `self.target` with the display state read now.
    fn open_session(&mut self) -> Result<(), CaptureError> {
        let state = self.display.query(monitor_of(self.target));
        self.display_state = state;
        let format = pool_format(state.hdr, self.hdr_tonemap);
        if format == DXGI_FORMAT_R16G16B16A16_FLOAT {
            self.converter.prepare_hdr()?;
        }
        self.shared.set_expected_format(format);
        let session = Session::start(&self.shared, self.target, self.cursor, self.min_interval)?;
        self.source_size = session.source_size();
        self.session = Some(session);
        self.error = None;
        self.converter.prepare_sdr(self.source_size)?;
        Ok(())
    }

    /// Shows or hides the mouse cursor in the capture (best effort).
    pub fn set_cursor(&mut self, visible: bool) {
        self.cursor = visible;
        if let Some(s) = &self.session {
            s.set_cursor(visible);
        }
    }

    /// Counters since creation.
    ///
    /// `frames_repeated` counts every non-fresh hand-out, including those caused by starvation;
    /// `starved` counts the ticks where a usable frame was waiting but no slot was free.
    pub fn stats(&self) -> CaptureStats {
        CaptureStats {
            frames_arrived: self.shared.arrived.load(Ordering::Relaxed),
            frames_used: self.used,
            frames_repeated: self.repeated,
            starved: self.starved,
            source_width: self.source_size.0,
            source_height: self.source_size.1,
            hdr: self.display_state.hdr,
        }
    }

    /// HDR state of the captured display as last read.
    #[doc(hidden)]
    pub fn display_state(&self) -> DisplayState {
        self.display_state
    }

    /// Diagnostic counters for the probe.
    #[doc(hidden)]
    pub fn diagnostics(&self) -> crate::CaptureDiagnostics {
        let s = &self.shared;
        let max_age = s.max_age.load(Ordering::Relaxed);
        let min_age = s.min_age.load(Ordering::Relaxed);
        crate::CaptureDiagnostics {
            dropped_size: s.dropped_size.load(Ordering::Relaxed),
            dropped_format: s.dropped_format.load(Ordering::Relaxed),
            replaced_unread: s.replaced_unread.load(Ordering::Relaxed),
            too_new: self.too_new,
            max_age: if max_age == i64::MIN { 0 } else { max_age },
            min_age: if min_age == i64::MAX { 0 } else { min_age },
        }
    }

    /// References handed out and not yet released.
    #[doc(hidden)]
    pub fn outstanding_tokens(&self) -> u32 {
        self.slots.outstanding()
    }

    /// The NV12 texture of `token`, for tests that read back a slot they hold.
    #[doc(hidden)]
    pub fn slot_texture(&self, token: u32) -> Option<&ID3D11Texture2D> {
        self.converter.slots.get(token as usize)
    }
}

/// Whether the captured window or monitor still exists.
///
/// Backstop for `GraphicsCaptureItem::Closed`: measured on the dev machine, that event never
/// fired for a destroyed window when the item was created on a thread without a message loop
/// (the video thread has none), so the target is also polled once per second.
fn target_exists(target: CaptureTarget) -> bool {
    match target {
        // SAFETY: plain call; any value is accepted.
        CaptureTarget::Window(w) => unsafe { IsWindow(Some(HWND(w as *mut _))) }.as_bool(),
        CaptureTarget::Monitor(m) => {
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            // SAFETY: `mi` is a valid MONITORINFO with cbSize set; a stale handle fails.
            unsafe { GetMonitorInfoW(HMONITOR(m as *mut _), &mut mi) }.as_bool()
        }
    }
}

/// The monitor whose HDR state applies to `target`.
pub(crate) fn monitor_of(target: CaptureTarget) -> isize {
    match target {
        CaptureTarget::Monitor(m) => m,
        CaptureTarget::Window(w) => {
            // SAFETY: plain call; an invalid HWND yields the nearest (primary) monitor.
            let m = unsafe { MonitorFromWindow(HWND(w as *mut _), MONITOR_DEFAULTTONEAREST) };
            m.0 as isize
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_source_is_send() {
        fn check<T: Send>() {}
        check::<FrameSource>();
    }
}
