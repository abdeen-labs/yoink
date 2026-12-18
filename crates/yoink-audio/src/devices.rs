// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Capture endpoints, for the microphone picker.

use windows::Win32::Media::Audio::{DEVICE_STATE_ACTIVE, eCapture, eConsole};

use crate::com::{com_scope, device_id, enumerator, friendly_name};
use crate::error::{AudioError, Ctx};

/// One active capture endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureDevice {
    /// Endpoint id, as used in [`RoutingPolicy::mic_device`](crate::RoutingPolicy::mic_device).
    pub id: String,
    /// Friendly name ("Microphone (Realtek Audio)"); the id when the name cannot be read.
    pub name: String,
    /// Whether this is the default capture endpoint for the console role.
    pub is_default: bool,
}

/// Every active capture endpoint, default first, then in the order Windows lists them.
pub fn list_capture_devices() -> Result<Vec<CaptureDevice>, AudioError> {
    let _com = com_scope()?;
    let en = enumerator()?;
    // SAFETY: plain COM call on a live enumerator. No default device is not an error here.
    let default_id = unsafe { en.GetDefaultAudioEndpoint(eCapture, eConsole) }
        .ok()
        .and_then(|d| device_id(&d).ok());
    // SAFETY: plain COM calls on live objects.
    let coll = unsafe { en.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) }
        .ctx("EnumAudioEndpoints(eCapture)")?;
    // SAFETY: as above.
    let n = unsafe { coll.GetCount() }.ctx("IMMDeviceCollection::GetCount")?;
    let mut out = Vec::with_capacity(n as usize);
    for i in 0..n {
        // SAFETY: `i` is below the collection's count.
        let Ok(dev) = (unsafe { coll.Item(i) }) else {
            continue;
        };
        let Ok(id) = device_id(&dev) else { continue };
        let name = friendly_name(&dev).unwrap_or_else(|| id.clone());
        let is_default = default_id.as_deref() == Some(id.as_str());
        out.push(CaptureDevice {
            id,
            name,
            is_default,
        });
    }
    out.sort_by_key(|d| !d.is_default);
    Ok(out)
}
