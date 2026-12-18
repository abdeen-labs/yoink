// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Test and probe helpers (hidden from the docs): test windows the probe and the hardware tests
//! create, a frame-clock driver, and colour verification that reads back only pixels inside the
//! test window's patches.
//!
//! Privacy: nothing here reads any pixel outside a test window this process created, and nothing
//! is written to disk.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{
    COLORREF, FILETIME, HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIFactory2,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetMonitorInfoW, HMONITOR,
    MONITORINFO, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, GetProcessTimes, GetThreadTimes,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    MSG, PM_REMOVE, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SW_SHOWNOACTIVATE, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WM_PAINT, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};
use yoink_media::{HNS_PER_SEC, Hns, frame_pts};
use yoink_win::{GpuDevice, PreciseTimer, QpcClock};

use crate::geometry::{Rect, dest_rect};
use crate::{CaptureError, FrameSource};

/// Makes this process per-monitor DPI aware (v2), so window coordinates are physical pixels and
/// match captured pixels. Harmless if already set.
pub fn set_dpi_aware() {
    // SAFETY: plain call with a predefined context; failure (already set) is ignored.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// Monitor rectangle in desktop coordinates `(left, top, width, height)`.
pub fn monitor_rect(monitor: isize) -> (i32, i32, i32, i32) {
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `mi` is a valid MONITORINFO with cbSize set.
    let _ = unsafe { GetMonitorInfoW(HMONITOR(monitor as *mut _), &mut mi) };
    let r = mi.rcMonitor;
    (r.left, r.top, r.right - r.left, r.bottom - r.top)
}

/// The eight test patches: name and pure 8-bit sRGB value, laid out 4 x 2 (row-major).
pub const PATCHES: [(&str, [u8; 3]); 8] = [
    ("white", [255, 255, 255]),
    ("black", [0, 0, 0]),
    ("grey128", [128, 128, 128]),
    ("red", [255, 0, 0]),
    ("green", [0, 255, 0]),
    ("blue", [0, 0, 255]),
    ("yellow", [255, 255, 0]),
    ("cyan", [0, 255, 255]),
];

/// BT.709 limited-range Y, Cb, Cr of an sRGB-encoded colour, as the video processor computes it
/// (no transfer conversion: input and output are both gamma 2.2-ish encoded).
pub fn expected_yuv(rgb: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(|v| v as f32 / 255.0);
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let cb = (b - y) / 1.8556;
    let cr = (r - y) / 1.5748;
    [16.0 + 219.0 * y, 128.0 + 224.0 * cb, 128.0 + 224.0 * cr]
}

fn patch_cell(i: usize, w: i32, h: i32) -> RECT {
    let (cw, ch) = (w / 4, h / 2);
    let (cx, cy) = ((i % 4) as i32, (i / 4) as i32);
    RECT {
        left: cx * cw,
        top: cy * ch,
        right: (cx + 1) * cw,
        bottom: (cy + 1) * ch,
    }
}

fn instance() -> HINSTANCE {
    // SAFETY: a null name returns the handle of the current executable.
    let m = unsafe { GetModuleHandleW(PCWSTR::null()) }.unwrap_or(HMODULE::default());
    HINSTANCE(m.0)
}

fn register_class(
    name: PCWSTR,
    proc_: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
) {
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(proc_),
        hInstance: instance(),
        lpszClassName: name,
        ..Default::default()
    };
    // SAFETY: `wc` is fully initialised; a second registration fails harmlessly.
    let _ = unsafe { RegisterClassExW(&wc) };
}

fn create_popup(class: PCWSTR, x: i32, y: i32, w: i32, h: i32) -> HWND {
    // SAFETY: the class is registered on this module; no parent, menu or creation parameter.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("yoink-capture test window"),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(instance()),
            None,
        )
    }
    .expect("CreateWindowExW");
    // SAFETY: `hwnd` was just created on this thread.
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    hwnd
}

unsafe extern "system" fn patch_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: called on the window's thread during WM_PAINT; every GDI object created is
            // deleted, and EndPaint balances BeginPaint.
            unsafe {
                let hdc = BeginPaint(hwnd, &mut ps);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                for (i, (_, [r, g, b])) in PATCHES.iter().enumerate() {
                    let cell = patch_cell(i, rc.right, rc.bottom);
                    let brush = CreateSolidBrush(COLORREF(
                        *r as u32 | (*g as u32) << 8 | (*b as u32) << 16,
                    ));
                    FillRect(hdc, &cell, brush);
                    let _ = DeleteObject(brush.into());
                }
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: plain call on the window's thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: default handling with the arguments received.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// A borderless, topmost, non-activating window showing [`PATCHES`] in a 4 x 2 grid. Runs its
/// own message loop on a helper thread; dropping it closes the window.
pub struct PatchWindow {
    hwnd: isize,
    rect: (i32, i32, i32, i32),
    thread: Option<JoinHandle<()>>,
}

impl PatchWindow {
    /// Shows the window at `(x, y)` with size `w x h` in desktop pixels (call
    /// [`set_dpi_aware`] first).
    pub fn show(x: i32, y: i32, w: i32, h: i32) -> Self {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let class = w!("YoinkCapturePatchWindow");
            register_class(class, patch_proc);
            let hwnd = create_popup(class, x, y, w, h);
            tx.send(hwnd.0 as isize).expect("send hwnd");
            let mut msg = MSG::default();
            // SAFETY: standard message loop on the window's thread.
            unsafe {
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        });
        let hwnd = rx.recv().expect("patch window");
        Self {
            hwnd,
            rect: (x, y, w, h),
            thread: Some(thread),
        }
    }

    /// The window handle as isize.
    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    /// The window rectangle `(x, y, w, h)` in desktop pixels.
    pub fn rect(&self) -> (i32, i32, i32, i32) {
        self.rect
    }

    /// Centre of patch `i` relative to the window's top-left corner.
    pub fn patch_center(&self, i: usize) -> (i32, i32) {
        let c = patch_cell(i, self.rect.2, self.rect.3);
        ((c.left + c.right) / 2, (c.top + c.bottom) / 2)
    }
}

impl Drop for PatchWindow {
    fn drop(&mut self) {
        // SAFETY: posting to a window of this process; harmless if it is already gone.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(self.hwnd as *mut _)),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            )
        };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

unsafe extern "system" fn plain_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: default handling with the arguments received.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// A borderless topmost window whose colour changes on every vertical blank: a flip-model swap
/// chain cleared to a new colour and presented with sync interval 1, on its own thread.
pub struct AnimWindow {
    hwnd: isize,
    stop: Arc<AtomicBool>,
    presents: Arc<AtomicU64>,
    thread: Option<JoinHandle<Hns>>,
}

impl AnimWindow {
    /// Shows the window at `(x, y)`, `w x h` desktop pixels, and starts presenting.
    pub fn show(x: i32, y: i32, w: i32, h: i32) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let presents = Arc::new(AtomicU64::new(0));
        let (tx, rx) = mpsc::channel();
        let (s, p) = (Arc::clone(&stop), Arc::clone(&presents));
        let thread = std::thread::spawn(move || {
            let class = w!("YoinkCaptureAnimWindow");
            register_class(class, plain_proc);
            let hwnd = create_popup(class, x, y, w, h);
            tx.send(hwnd.0 as isize).expect("send hwnd");
            animate(hwnd, w as u32, h as u32, &s, &p);
            // SAFETY: the window was created on this thread.
            let _ = unsafe { DestroyWindow(hwnd) };
            current_thread_cpu()
        });
        let hwnd = rx.recv().expect("anim window");
        Self {
            hwnd,
            stop,
            presents,
            thread: Some(thread),
        }
    }

    /// The window handle as isize.
    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    /// Presents so far.
    pub fn presents(&self) -> u64 {
        self.presents.load(Ordering::Relaxed)
    }

    /// Stops the animation and returns the CPU time its thread used (100 ns units).
    pub fn stop(mut self) -> Hns {
        self.stop.store(true, Ordering::Relaxed);
        self.thread
            .take()
            .map(|t| t.join().unwrap_or(0))
            .unwrap_or(0)
    }
}

impl Drop for AnimWindow {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn animate(hwnd: HWND, w: u32, h: u32, stop: &AtomicBool, presents: &AtomicU64) {
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    // SAFETY: default hardware adapter; out-pointers receive owned interfaces.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    }
    .expect("D3D11CreateDevice");
    let (device, context) = (device.unwrap(), context.unwrap());
    // SAFETY: plain factory creation.
    let factory: IDXGIFactory2 = unsafe { CreateDXGIFactory1() }.expect("factory");
    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: w,
        Height: h,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
        ..Default::default()
    };
    // SAFETY: `device` and `hwnd` are live; `desc` outlives the call.
    let swap = unsafe { factory.CreateSwapChainForHwnd(&device, hwnd, &desc, None, None) }
        .expect("CreateSwapChainForHwnd");
    // SAFETY: buffer 0 of a flip-model swap chain is the current back buffer.
    let back: ID3D11Texture2D = unsafe { swap.GetBuffer(0) }.expect("GetBuffer");
    let mut rtv: Option<ID3D11RenderTargetView> = None;
    // SAFETY: `back` is a live render-target texture.
    unsafe { device.CreateRenderTargetView(&back, None, Some(&mut rtv)) }.expect("RTV");
    let rtv = rtv.unwrap();
    let mut n = 0u64;
    let mut msg = MSG::default();
    while !stop.load(Ordering::Relaxed) {
        // SAFETY: message pump on the window's thread.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let t = n as f32 * 0.07;
        let c = [
            0.5 + 0.5 * t.sin(),
            0.5 + 0.5 * (t + 2.1).sin(),
            0.5 + 0.5 * (t + 4.2).sin(),
            1.0,
        ];
        // SAFETY: `rtv` views the current back buffer; Present with sync interval 1 blocks to the
        // next vertical blank.
        unsafe {
            context.ClearRenderTargetView(&rtv, &c);
            let _ = swap.Present(1, DXGI_PRESENT(0));
        }
        n += 1;
        presents.store(n, Ordering::Relaxed);
    }
}

/// Average Y, U, V of a 16 x 16 block of an NV12 texture starting at `(x, y)` (rounded down to
/// even), sampled from its centre 8 x 8 luma / 4 x 4 chroma pixels. Copies only that block to a
/// staging texture.
pub fn read_nv12_block(gpu: &GpuDevice, tex: &ID3D11Texture2D, x: u32, y: u32) -> [f32; 3] {
    const B: u32 = 16;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: `tex` is live; `desc` is a valid out-pointer.
    unsafe { tex.GetDesc(&mut desc) };
    let x = (x.min(desc.Width - B)) & !1;
    let y = (y.min(desc.Height - B)) & !1;
    let sd = D3D11_TEXTURE2D_DESC {
        Width: B,
        Height: B,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut st = None;
    // SAFETY: valid descriptor, no initial data.
    unsafe { gpu.device.CreateTexture2D(&sd, None, Some(&mut st)) }.expect("staging NV12");
    let st = st.unwrap();
    let bx = D3D11_BOX {
        left: x,
        top: y,
        front: 0,
        right: x + B,
        bottom: y + B,
        back: 1,
    };
    let mut sum = [0f64; 3];
    // SAFETY: the box is inside `tex` and even-aligned as NV12 requires; the mapping is read
    // within its pitch (luma rows 0..16, chroma rows 16..24) and unmapped before `st` drops.
    unsafe {
        gpu.context
            .CopySubresourceRegion(&st, 0, 0, 0, 0, tex, 0, Some(&bx));
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        gpu.context
            .Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m))
            .expect("map staging");
        let base = m.pData as *const u8;
        let pitch = m.RowPitch as usize;
        for row in 4..12 {
            for col in 4..12 {
                sum[0] += *base.add(row * pitch + col) as f64;
            }
        }
        let uv = base.add(pitch * B as usize);
        for row in 2..6 {
            for col in 2..6 {
                sum[1] += *uv.add(row * pitch + col * 2) as f64;
                sum[2] += *uv.add(row * pitch + col * 2 + 1) as f64;
            }
        }
        gpu.context.Unmap(&st, 0);
    }
    [
        (sum[0] / 64.0) as f32,
        (sum[1] / 16.0) as f32,
        (sum[2] / 16.0) as f32,
    ]
}

/// One row of the colour table.
#[derive(Clone, Debug)]
pub struct PatchCheck {
    /// Patch name.
    pub name: &'static str,
    /// Where it was sampled in the output (block origin).
    pub at: (u32, u32),
    /// Measured Y, U, V.
    pub measured: [f32; 3],
    /// Expected BT.709 limited-range Y, U, V.
    pub expected: [f32; 3],
    /// Largest absolute difference in code values.
    pub max_diff: f32,
}

/// Result of [`check_colors`].
#[derive(Clone, Debug)]
pub struct ColorReport {
    /// Output size.
    pub out: (u32, u32),
    /// Where the source landed in the output.
    pub dest: Rect,
    /// Per-patch measurements.
    pub patches: Vec<PatchCheck>,
    /// Letterbox sample `(at, measured)` when the source does not fill the output.
    pub letterbox: Option<((u32, u32), [f32; 3])>,
    /// Allowed difference in code values.
    pub tolerance: f32,
}

impl ColorReport {
    /// True if every patch and the letterbox are within tolerance. Because the eight colours are
    /// all different and the 4 x 2 layout has no symmetry, a mirrored or flipped picture fails
    /// here too.
    pub fn passed(&self) -> bool {
        self.patches.iter().all(|p| p.max_diff <= self.tolerance)
            && self
                .letterbox
                .is_none_or(|(_, m)| letterbox_diff(m) <= self.tolerance)
    }

    /// The table as text.
    pub fn table(&self) -> String {
        let mut s = format!(
            "output {}x{}, picture at {},{} {}x{}\n{:<8} {:>11} {:>17} {:>17} {:>5}\n",
            self.out.0,
            self.out.1,
            self.dest.x,
            self.dest.y,
            self.dest.w,
            self.dest.h,
            "patch",
            "at",
            "measured Y U V",
            "expected Y U V",
            "diff"
        );
        for p in &self.patches {
            s += &format!(
                "{:<8} {:>5},{:<5} {:>5.1} {:>5.1} {:>5.1} {:>5.1} {:>5.1} {:>5.1} {:>5.1} {}\n",
                p.name,
                p.at.0,
                p.at.1,
                p.measured[0],
                p.measured[1],
                p.measured[2],
                p.expected[0],
                p.expected[1],
                p.expected[2],
                p.max_diff,
                if p.max_diff <= self.tolerance {
                    "ok"
                } else {
                    "FAIL"
                }
            );
        }
        match self.letterbox {
            Some((at, m)) => {
                s += &format!(
                    "{:<8} {:>5},{:<5} {:>5.1} {:>5.1} {:>5.1}  16.0 128.0 128.0 {:>5.1} {}\n",
                    "letterbox",
                    at.0,
                    at.1,
                    m[0],
                    m[1],
                    m[2],
                    letterbox_diff(m),
                    if letterbox_diff(m) <= self.tolerance {
                        "ok"
                    } else {
                        "FAIL"
                    }
                )
            }
            None => s += "letterbox: n/a (source fills the output)\n",
        }
        s
    }
}

fn letterbox_diff(m: [f32; 3]) -> f32 {
    (m[0] - 16.0)
        .abs()
        .max((m[1] - 128.0).abs())
        .max((m[2] - 128.0).abs())
}

/// Reads back the patches of `window` (and one letterbox block) from slot `token` of `source`.
///
/// `source_origin` is the desktop position of the captured source's top-left pixel and
/// `source_size` its size (the monitor rectangle, or the window rectangle for window capture).
pub fn check_colors(
    gpu: &GpuDevice,
    source: &FrameSource,
    token: u32,
    source_origin: (i32, i32),
    source_size: (u32, u32),
    window: &PatchWindow,
) -> ColorReport {
    let tex = source.slot_texture(token).expect("token");
    let out = source.output_size();
    let dest = dest_rect(source_size, out);
    let (wx, wy, _, _) = window.rect();
    let mut patches = Vec::new();
    for (i, (name, rgb)) in PATCHES.iter().enumerate() {
        let (cx, cy) = window.patch_center(i);
        let sx = (wx + cx - source_origin.0) as i64;
        let sy = (wy + cy - source_origin.1) as i64;
        let ox = dest.x as i64 + sx * dest.w as i64 / source_size.0 as i64;
        let oy = dest.y as i64 + sy * dest.h as i64 / source_size.1 as i64;
        let at = ((ox - 8).max(0) as u32, (oy - 8).max(0) as u32);
        let measured = read_nv12_block(gpu, tex, at.0, at.1);
        let expected = expected_yuv(*rgb);
        let max_diff = (0..3)
            .map(|c| (measured[c] - expected[c].round()).abs())
            .fold(0.0, f32::max);
        patches.push(PatchCheck {
            name,
            at,
            measured,
            expected,
            max_diff,
        });
    }
    let letterbox = if dest.y >= 16 {
        let at = ((out.0 / 2) & !1, 0);
        Some((at, read_nv12_block(gpu, tex, at.0, at.1)))
    } else if dest.x >= 16 {
        let at = (0, (out.1 / 2) & !1);
        Some((at, read_nv12_block(gpu, tex, at.0, at.1)))
    } else {
        None
    };
    ColorReport {
        out,
        dest,
        patches,
        letterbox,
        tolerance: 3.0,
    }
}

/// What [`drive`] observed.
#[derive(Clone, Debug, Default)]
pub struct DriveReport {
    /// Ticks run.
    pub ticks: u64,
    /// Fresh hand-outs.
    pub fresh: u64,
    /// Tick index of the first fresh frame.
    pub first_fresh_tick: Option<u64>,
    /// Largest lateness of a tick in 100 ns units.
    pub max_late: Hns,
    /// Token-rule violations seen (a fresh token that was still held, or a repeat that changed
    /// token).
    pub violations: u64,
}

/// Runs the frame clock like the daemon will, with every token held for `hold` ticks (at least
/// one) before it is released. Returns with all tokens released.
pub fn drive(
    source: &mut FrameSource,
    clock: &QpcClock,
    timer: &PreciseTimer,
    fps: u32,
    ticks: u64,
    hold: u64,
) -> Result<DriveReport, CaptureError> {
    let interval = HNS_PER_SEC / fps as Hns;
    let t0 = clock.now() + interval;
    let mut held: std::collections::VecDeque<(u64, u32)> = Default::default();
    let mut rep = DriveReport::default();
    let mut last_token: Option<u32> = None;
    for n in 0..ticks {
        let slot_time = t0 + frame_pts(n as i64, fps);
        let tick = slot_time + interval / 2;
        timer.sleep_until(clock, tick);
        rep.max_late = rep.max_late.max(clock.now() - tick);
        while let Some(&(due, t)) = held.front() {
            if due > n {
                break;
            }
            source.release(t);
            held.pop_front();
        }
        let f = source.frame_for_slot(slot_time, interval)?;
        if f.fresh {
            rep.fresh += 1;
            rep.first_fresh_tick.get_or_insert(n);
            if held.iter().any(|&(_, t)| t == f.token) {
                rep.violations += 1;
            }
        } else if last_token.is_some_and(|t| t != f.token) {
            rep.violations += 1;
        }
        last_token = Some(f.token);
        held.push_back((n + hold.max(1), f.token));
        rep.ticks += 1;
    }
    for (_, t) in held {
        source.release(t);
    }
    Ok(rep)
}

fn filetime_hns(f: FILETIME) -> Hns {
    ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as Hns
}

/// Kernel plus user CPU time of the calling thread, in 100 ns units.
pub fn current_thread_cpu() -> Hns {
    let (mut c, mut e, mut k, mut u) = Default::default();
    // SAFETY: the pseudo-handle of the current thread; all out-pointers are valid FILETIMEs.
    if unsafe { GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) }.is_err() {
        return 0;
    }
    filetime_hns(k) + filetime_hns(u)
}

/// Kernel plus user CPU time of this process, in 100 ns units.
pub fn process_cpu() -> Hns {
    let (mut c, mut e, mut k, mut u) = Default::default();
    // SAFETY: the pseudo-handle of the current process; all out-pointers are valid FILETIMEs.
    if unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) }.is_err() {
        return 0;
    }
    filetime_hns(k) + filetime_hns(u)
}
