// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The small topmost window of the helper processes (`selftest sync` flash, `bench --animate`
//! moving bars), the helpers' stdin watcher, and the animation helper itself.
//!
//! The window is `WS_POPUP` with `WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`, shown
//! with `SW_SHOWNOACTIVATE`: it never takes focus. Helpers run only as children of a self-test or
//! bench, never during normal daemon operation.

use std::io::BufRead;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, BeginPaint, DKGRAY_BRUSH, EndPaint, FillRect, GetStockObject, HBRUSH,
    InvalidateRect, PAINTSTRUCT, UpdateWindow, WHITE_BRUSH,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetWindowRect, MSG,
    MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT, RegisterClassExW,
    SW_SHOWNOACTIVATE, ShowWindow, TranslateMessage, WM_ERASEBKGND, WM_NCHITTEST, WM_PAINT,
    WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

/// What the window paints: 0 black, 1 white, 2.. animation frame `n - 2`.
static PAINT: AtomicU32 = AtomicU32::new(0);
/// `WM_NCHITTEST` answer that lets clicks through (`HTTRANSPARENT`).
const HT_TRANSPARENT: isize = -1;

/// Size of the animation window.
pub const ANIMATE_SIZE: (i32, i32) = (480, 270);
/// The animation helper gives up after this long even if stdin stays open.
const ANIMATE_MAX: Duration = Duration::from_secs(3600);

/// Makes this process per-monitor DPI aware (v2), so window coordinates are physical pixels.
pub fn set_dpi_aware() {
    // SAFETY: plain call with a predefined context value, made before any window exists.
    let r = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if let Err(e) = r {
        eprintln!("helper: SetProcessDpiAwarenessContext failed: {e}");
    }
}

fn stock(which: windows::Win32::Graphics::Gdi::GET_STOCK_OBJECT_FLAGS) -> HBRUSH {
    // SAFETY: stock objects are owned by the system and never freed.
    HBRUSH(unsafe { GetStockObject(which) }.0)
}

fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: called for WM_PAINT on the window's own thread; BeginPaint/EndPaint are paired.
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
    let mut rc = RECT::default();
    // SAFETY: `hwnd` is our live window and `rc` a writable RECT; client = window for WS_POPUP.
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc) };
    let v = PAINT.load(Ordering::Relaxed);
    // SAFETY: `hdc` is the paint DC from BeginPaint; rectangles are local values; stock brushes
    // never need freeing.
    unsafe {
        match v {
            0 => {
                FillRect(hdc, &rc, stock(BLACK_BRUSH));
            }
            1 => {
                FillRect(hdc, &rc, stock(WHITE_BRUSH));
            }
            n => {
                // Moving bars: 8 px per frame, so every refresh shows a different picture.
                FillRect(hdc, &rc, stock(DKGRAY_BRUSH));
                let width = rc.right.max(1);
                let shift = ((n - 2) as i32 * 8).rem_euclid(width);
                for i in 0..6 {
                    let x = (shift + i * width / 6).rem_euclid(width);
                    let bar = RECT {
                        left: x,
                        top: 0,
                        right: (x + width / 24).min(width),
                        bottom: rc.bottom,
                    };
                    FillRect(hdc, &bar, stock(WHITE_BRUSH));
                }
            }
        }
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        // Everything is painted in WM_PAINT.
        WM_ERASEBKGND => LRESULT(1),
        WM_NCHITTEST => LRESULT(HT_TRANSPARENT),
        // SAFETY: default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// A shown helper window; destroyed on drop.
pub struct HelperWindow {
    hwnd: HWND,
}

impl HelperWindow {
    /// Creates and shows the window at `x, y` (physical pixels), `w x h`, black.
    pub fn create(x: i32, y: i32, w: i32, h: i32) -> Result<HelperWindow, String> {
        PAINT.store(0, Ordering::Relaxed);
        // SAFETY: handle of this executable.
        let instance = unsafe { GetModuleHandleW(PCWSTR::null()) }
            .map_err(|e| format!("GetModuleHandleW: {e}"))?;
        let class = w!("YoinkHelperWindow");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hbrBackground: stock(BLACK_BRUSH),
            lpszClassName: class,
            ..Default::default()
        };
        // SAFETY: `wc` is fully initialised and its strings are static. Registering twice in one
        // process fails harmlessly (only one window per helper process exists).
        let _ = unsafe { RegisterClassExW(&wc) };
        // SAFETY: the class is registered; the window belongs to this thread.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class,
                w!("Yoink self-test"),
                WS_POPUP,
                x,
                y,
                w,
                h,
                None,
                None,
                Some(instance.into()),
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW: {e}"))?;
        // SAFETY: our window; SW_SHOWNOACTIVATE never activates it.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(hwnd);
        }
        pump();
        Ok(HelperWindow { hwnd })
    }

    /// The window rectangle in physical pixels (`x, y, w, h`).
    pub fn rect(&self) -> Result<(i32, i32, i32, i32), String> {
        let mut r = RECT::default();
        // SAFETY: our live window; `r` is writable.
        unsafe { GetWindowRect(self.hwnd, &mut r) }.map_err(|e| format!("GetWindowRect: {e}"))?;
        Ok((r.left, r.top, r.right - r.left, r.bottom - r.top))
    }

    /// The window handle as an integer (printed by the animation helper for the game tests).
    pub fn handle(&self) -> isize {
        self.hwnd.0 as isize
    }

    /// Sets what the window shows and repaints it now (synchronously).
    pub fn show(&self, value: u32) {
        PAINT.store(value, Ordering::Relaxed);
        // SAFETY: our live window, on its own thread.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
            let _ = UpdateWindow(self.hwnd);
        }
    }
}

impl Drop for HelperWindow {
    fn drop(&mut self) {
        // SAFETY: our window, destroyed once on the thread that created it.
        let _ = unsafe { DestroyWindow(self.hwnd) };
        pump();
    }
}

/// Dispatches every queued message of this thread.
pub fn pump() {
    let mut msg = MSG::default();
    // SAFETY: standard message pump on the thread that owns the helper window.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Pumps messages until `deadline` (or until `stop` returns true, checked at least every 5 ms).
pub fn pump_until(deadline: Instant, mut stop: impl FnMut() -> bool) -> bool {
    loop {
        pump();
        if stop() {
            return true;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        let ms = left.as_millis().clamp(1, 5) as u32;
        // SAFETY: no handles; waits for input on this thread's queue or the timeout.
        let _ = unsafe { MsgWaitForMultipleObjects(None, false, ms, QS_ALLINPUT) };
    }
}

/// What the helper's stdin said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stdin {
    /// A line.
    Line(String),
    /// End of input (the parent closed the pipe or exited).
    Closed,
}

/// Reads stdin on a thread; lines and the end arrive on the returned channel.
pub fn watch_stdin() -> Receiver<Stdin> {
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new()
        .name("helper-stdin".into())
        .spawn(move || {
            for l in std::io::stdin().lock().lines() {
                match l {
                    Ok(l) => {
                        if tx.send(Stdin::Line(l.trim().to_owned())).is_err() {
                            return;
                        }
                    }
                    Err(_) => break,
                }
            }
            let _ = tx.send(Stdin::Closed);
        });
    rx
}

/// `bench-animate-helper`: a 480 x 270 window in the top-left corner of the primary display whose
/// bars move on every display refresh, until stdin closes. Prints `ready <hwnd>` once shown
/// (the handle in decimal: the hardware tests use this window as a stand-in game and write the
/// handle into the daemon's `YOINK_TEST_FOREGROUND_FILE`).
pub fn run_animate() -> i32 {
    set_dpi_aware();
    let win = match HelperWindow::create(0, 0, ANIMATE_SIZE.0, ANIMATE_SIZE.1) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("animate helper: {e}");
            return 1;
        }
    };
    let stdin = watch_stdin();
    println!("ready {}", win.handle());
    let end = Instant::now() + ANIMATE_MAX;
    let mut n: u32 = 0;
    while Instant::now() < end {
        if matches!(
            stdin.try_recv(),
            Ok(Stdin::Closed) | Err(std::sync::mpsc::TryRecvError::Disconnected)
        ) {
            break;
        }
        n = n.wrapping_add(1);
        win.show(2 + n % 1_000_000);
        pump();
        // One picture per composition: DwmFlush blocks until the next present.
        // SAFETY: plain call.
        if unsafe { DwmFlush() }.is_err() {
            std::thread::sleep(Duration::from_millis(4));
        }
    }
    drop(win);
    0
}
