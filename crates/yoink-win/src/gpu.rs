// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The shared D3D11 device.

use windows::Win32::Foundation::{HMODULE, POINT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1,
};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::core::Interface;

use crate::error::{Error, Result, ResultExt};
use crate::util::from_wide;

/// A D3D11 device with multithread protection on, plus facts about its adapter.
///
/// `Clone` is cheap (COM reference counts). `Send + Sync`: the D3D11 device is free-threaded and
/// the immediate context is serialized by multithread protection.
#[derive(Clone, Debug)]
pub struct GpuDevice {
    /// The device.
    pub device: ID3D11Device,
    /// Its immediate context.
    pub context: ID3D11DeviceContext,
    /// Adapter LUID: `(HighPart as i64) << 32 | LowPart as i64`.
    pub adapter_luid: i64,
    /// Adapter description, e.g. "NVIDIA GeForce RTX 4070 Ti".
    pub adapter_name: String,
    /// PCI vendor id: 0x10DE NVIDIA, 0x1002 AMD, 0x8086 Intel.
    pub vendor_id: u32,
}

impl GpuDevice {
    /// Device on the adapter that drives `monitor` (an HMONITOR as isize), or on the default
    /// adapter when None or when the monitor is not found.
    ///
    /// Flags `D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT`, feature level
    /// 11_1 then 11_0, multithread protection on.
    pub fn for_monitor(monitor: Option<isize>) -> Result<Self> {
        // SAFETY: plain factory creation; the returned interface is reference counted.
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ctx("CreateDXGIFactory1")?;

        let adapter = match monitor.and_then(|m| find_adapter_for_monitor(&factory, m)) {
            Some(a) => a,
            None => {
                if let Some(m) = monitor {
                    log::warn!(
                        "monitor {m:#x} not found on any adapter; using the default adapter"
                    );
                }
                // SAFETY: `factory` is a live factory; index 0 is the default adapter.
                unsafe { factory.EnumAdapters1(0) }.ctx("IDXGIFactory1::EnumAdapters1")?
            }
        };
        // SAFETY: `adapter` is a live adapter.
        let desc = unsafe { adapter.GetDesc1() }.ctx("IDXGIAdapter1::GetDesc1")?;

        let levels: [D3D_FEATURE_LEVEL; 2] = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        // SAFETY: `adapter` is live, `levels` outlives the call, and the out-pointers point to
        // local `Option`s that receive owned interfaces. With an explicit adapter the driver type
        // must be UNKNOWN and the software module null.
        unsafe {
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .ctx("D3D11CreateDevice")?;
        let device =
            device.ok_or_else(|| Error::Message("D3D11CreateDevice returned no device".into()))?;
        let context = context
            .ok_or_else(|| Error::Message("D3D11CreateDevice returned no context".into()))?;

        let mt: ID3D11Multithread = device.cast().ctx("ID3D11Device as ID3D11Multithread")?;
        // SAFETY: `mt` is a live interface of the device; the return value is the previous state.
        let _ = unsafe { mt.SetMultithreadProtected(true) };

        Ok(Self {
            device,
            context,
            adapter_luid: ((desc.AdapterLuid.HighPart as i64) << 32)
                | desc.AdapterLuid.LowPart as i64,
            adapter_name: from_wide(&desc.Description),
            vendor_id: desc.VendorId,
        })
    }

    /// `IDXGIDevice::SetGPUThreadPriority`, with `priority` clamped to -7..=7.
    pub fn set_gpu_thread_priority(&self, priority: i32) -> Result<()> {
        let dxgi: IDXGIDevice = self.device.cast().ctx("ID3D11Device as IDXGIDevice")?;
        // SAFETY: `dxgi` is a live interface; the priority is within the documented range.
        unsafe { dxgi.SetGPUThreadPriority(priority.clamp(-7, 7)) }
            .ctx("IDXGIDevice::SetGPUThreadPriority")
    }
}

/// The HMONITOR of the primary display, as isize.
pub fn primary_monitor() -> isize {
    // SAFETY: plain call; MONITOR_DEFAULTTOPRIMARY always returns a valid monitor handle.
    let m = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    m.0 as isize
}

fn find_adapter_for_monitor(factory: &IDXGIFactory1, monitor: isize) -> Option<IDXGIAdapter1> {
    for i in 0.. {
        // SAFETY: `factory` is live; enumeration ends with DXGI_ERROR_NOT_FOUND.
        let adapter = unsafe { factory.EnumAdapters1(i) }.ok()?;
        for j in 0.. {
            // SAFETY: `adapter` is live; enumeration ends with DXGI_ERROR_NOT_FOUND.
            let Ok(output) = (unsafe { adapter.EnumOutputs(j) }) else {
                break;
            };
            // SAFETY: `output` is live.
            if let Ok(desc) = unsafe { output.GetDesc() }
                && desc.Monitor.0 as isize == monitor
            {
                return Some(adapter);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_device_is_send_sync_clone() {
        fn check<T: Send + Sync + Clone>() {}
        check::<GpuDevice>();
    }

    #[test]
    #[ignore = "hardware"]
    fn hw_create_devices() {
        let d = GpuDevice::for_monitor(None).expect("default adapter");
        println!(
            "default: adapter \"{}\" vendor {:#06x} luid {:#018x}",
            d.adapter_name, d.vendor_id, d.adapter_luid
        );
        let m = primary_monitor();
        assert_ne!(m, 0);
        let p = GpuDevice::for_monitor(Some(m)).expect("primary monitor adapter");
        println!(
            "primary monitor {m:#x}: adapter \"{}\" vendor {:#06x} luid {:#018x}",
            p.adapter_name, p.vendor_id, p.adapter_luid
        );
        p.set_gpu_thread_priority(-2).expect("SetGPUThreadPriority");
        let unknown = GpuDevice::for_monitor(Some(0x7fff_0000)).expect("fallback");
        assert_eq!(unknown.adapter_luid, d.adapter_luid);
    }
}
