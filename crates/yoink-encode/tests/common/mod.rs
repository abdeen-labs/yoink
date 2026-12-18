// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Helpers shared by the hardware tests: a counting allocator, a stdout logger, temp dirs,
//! FFmpeg discovery, NV12 test textures and ADTS wrapping.

#![allow(dead_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_WRITE, D3D11_MAP_WRITE,
    D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use yoink_win::GpuDevice;

// ---------------------------------------------------------------- counting allocator

/// Counts allocations made by threads that enabled counting.
pub struct CountingAlloc;

static ALLOCS: AtomicU64 = AtomicU64::new(0);
thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
}

fn note() {
    if COUNTING.try_with(|c| c.get()).unwrap_or(false) {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
    }
}

// SAFETY: forwards every call unchanged to the system allocator; the counter has no effect on
// the returned memory.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note();
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: same contract as the caller's.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note();
        // SAFETY: same contract as the caller's.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

/// Runs `f` with allocation counting on for this thread; returns the count and `f`'s result.
pub fn count_allocs<R>(f: impl FnOnce() -> R) -> (u64, R) {
    let before = ALLOCS.load(Ordering::Relaxed);
    COUNTING.with(|c| c.set(true));
    let r = f();
    COUNTING.with(|c| c.set(false));
    (ALLOCS.load(Ordering::Relaxed) - before, r)
}

// ---------------------------------------------------------------- logger

struct StdoutLogger;

impl log::Log for StdoutLogger {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.level() <= log::Level::Info
    }
    fn log(&self, r: &log::Record<'_>) {
        if self.enabled(r.metadata()) {
            println!("  [{}] {}", r.level(), r.args());
        }
    }
    fn flush(&self) {}
}

static LOGGER: StdoutLogger = StdoutLogger;

/// Routes `log` output (info and above) to stdout.
pub fn init_logger() {
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}

// ---------------------------------------------------------------- temp dir and ffmpeg

/// A unique directory under the system temp dir, deleted on drop.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Self {
        let mut b = [0u8; 8];
        yoink_win::util::random_bytes(&mut b).expect("random");
        let name = format!(
            "yoink-encode-{tag}-{}-{:016x}",
            std::process::id(),
            u64::from_le_bytes(b)
        );
        let p = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&p).expect("create temp dir");
        Self(p)
    }
    pub fn path(&self, file: &str) -> PathBuf {
        self.0.join(file)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether `tool -version` runs. Prints a skip message when it does not.
pub fn have_tool(tool: &str) -> bool {
    let ok = Command::new(tool)
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        println!("SKIP: `{tool}` is not on PATH; the FFmpeg checks of this test are skipped");
    }
    ok
}

/// Runs a command; returns (exit success, stdout, stderr).
pub fn run(cmd: &str, args: &[&str]) -> (bool, Vec<u8>, String) {
    let o = Command::new(cmd).args(args).output().expect("spawn");
    (
        o.status.success(),
        o.stdout,
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

pub fn path_str(p: &Path) -> &str {
    p.to_str().expect("utf-8 path")
}

// ---------------------------------------------------------------- NV12 textures

/// The texture description the capture crate uses for its NV12 slots.
pub fn slot_desc(w: u32, h: u32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    }
}

/// Creates an NV12 slot texture and fills it from the CPU: `fill(y_plane, uv_plane, pitch)`,
/// where the Y plane has `h` rows and the interleaved UV plane `h / 2` rows of `pitch` bytes.
pub fn make_nv12(
    gpu: &GpuDevice,
    w: u32,
    h: u32,
    fill: impl FnOnce(&mut [u8], &mut [u8], usize),
) -> ID3D11Texture2D {
    let desc = slot_desc(w, h);
    let mut tex = None;
    // SAFETY: `desc` is valid; the out-pointer points to a local.
    unsafe { gpu.device.CreateTexture2D(&desc, None, Some(&mut tex)) }
        .expect("CreateTexture2D (NV12 slot)");
    let tex = tex.expect("texture");

    let mut sdesc = desc;
    sdesc.Usage = D3D11_USAGE_STAGING;
    sdesc.BindFlags = 0;
    sdesc.CPUAccessFlags = D3D11_CPU_ACCESS_WRITE.0 as u32;
    let mut staging = None;
    // SAFETY: as above.
    unsafe { gpu.device.CreateTexture2D(&sdesc, None, Some(&mut staging)) }
        .expect("CreateTexture2D (staging)");
    let staging = staging.expect("staging");

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: `staging` is a CPU-writable staging texture; `mapped` receives the mapping.
    unsafe {
        gpu.context
            .Map(&staging, 0, D3D11_MAP_WRITE, 0, Some(&mut mapped))
    }
    .expect("Map");
    let pitch = mapped.RowPitch as usize;
    let total = pitch * (h as usize + h as usize / 2);
    // SAFETY: an NV12 staging mapping holds `h` Y rows followed by `h / 2` UV rows of `pitch`
    // bytes each, valid until Unmap.
    let bytes = unsafe { std::slice::from_raw_parts_mut(mapped.pData.cast::<u8>(), total) };
    let (y, uv) = bytes.split_at_mut(pitch * h as usize);
    fill(y, uv, pitch);
    // SAFETY: balances the Map.
    unsafe { gpu.context.Unmap(&staging, 0) };
    // SAFETY: same size and format; `tex` is a default-usage texture.
    unsafe { gpu.context.CopyResource(&tex, &staging) };
    tex
}

/// A moving pattern: diagonal bars and a gradient, shifted by `phase`.
pub fn pattern_texture(gpu: &GpuDevice, w: u32, h: u32, phase: u32) -> ID3D11Texture2D {
    make_nv12(gpu, w, h, |y, uv, pitch| {
        for r in 0..h as usize {
            let row = &mut y[r * pitch..r * pitch + w as usize];
            for (c, p) in row.iter_mut().enumerate() {
                let v = ((c + r + phase as usize * 8) / 32) % 2;
                *p = if v == 0 {
                    (16 + (c * 200 / w as usize)) as u8
                } else {
                    (235 - (r * 150 / h as usize)) as u8
                };
            }
        }
        for r in 0..h as usize / 2 {
            let row = &mut uv[r * pitch..r * pitch + w as usize];
            for (c, p) in row.chunks_mut(2).enumerate() {
                p[0] = (64 + ((c + phase as usize * 4) % 128)) as u8;
                p[1] = (192 - (r % 128)) as u8;
            }
        }
    })
}

/// A texture of uniform random noise (seeded) of `amplitude` around a gradient that moves with
/// `seed`, which costs an encoder real bits. `amplitude` 110 is full-range white noise.
pub fn noise_texture(gpu: &GpuDevice, w: u32, h: u32, seed: u64, amplitude: u8) -> ID3D11Texture2D {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut next = move || {
        // xorshift64*
        s ^= s >> 12;
        s ^= s << 25;
        s ^= s >> 27;
        s.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };
    let a = amplitude.min(110) as i32;
    let span = 2 * a as u64 + 1;
    let shift = seed as usize * 16;
    make_nv12(gpu, w, h, |y, uv, pitch| {
        for r in 0..h as usize {
            let row = &mut y[r * pitch..r * pitch + w as usize];
            for (c, d) in row.iter_mut().enumerate() {
                let base = 126 + ((((c + shift) % 512) as i32 - 256) * (110 - a) / 256);
                let n = (next() % span) as i32 - a;
                *d = (base + n).clamp(16, 235) as u8;
            }
        }
        for r in 0..h as usize / 2 {
            for d in uv[r * pitch..r * pitch + w as usize].iter_mut() {
                let n = (next() % span) as i32 - a;
                *d = (128 + n / 2).clamp(16, 240) as u8;
            }
        }
    })
}

// ---------------------------------------------------------------- ADTS

/// Appends `frame` (raw AAC-LC, 48 kHz, stereo) with a 7-byte ADTS header to `out`.
pub fn push_adts(out: &mut Vec<u8>, frame: &[u8]) {
    let len = frame.len() + 7;
    let profile = 1u8; // AAC LC (object type 2) minus 1
    let freq_idx = 3u8; // 48 kHz
    let chan = 2u8;
    out.extend_from_slice(&[
        0xFF,
        0xF1, // MPEG-4, layer 0, no CRC
        (profile << 6) | (freq_idx << 2) | (chan >> 2),
        ((chan & 3) << 6) | ((len >> 11) as u8 & 0x03),
        ((len >> 3) & 0xFF) as u8,
        (((len & 7) as u8) << 5) | 0x1F,
        0xFC,
    ]);
    out.extend_from_slice(frame);
}
