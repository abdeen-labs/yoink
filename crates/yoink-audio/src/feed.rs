// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! WASAPI capture clients: process loopback, endpoint loopback on an output device and capture
//! endpoints, polled without events (D-11).

use std::mem::ManuallyDrop;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use windows::Win32::Foundation::E_NOINTERFACE;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
    AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
    AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
    ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
    IAudioCaptureClient, IAudioClient, IMMDevice,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
    WAVEFORMATEX,
};
use windows::Win32::System::Com::BLOB;
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{HRESULT, IUnknown, Interface};
use windows_core::implement;

use crate::error::{AudioError, Ctx};

/// Device buffer length: 500 ms.
pub(crate) const BUFFER_HNS: i64 = 5_000_000;
/// Longest wait for process-loopback activation.
const ACTIVATION_TIMEOUT: Duration = Duration::from_secs(5);
/// Upper bound on packets read from one client in one poll.
const MAX_PACKETS_PER_POLL: usize = 256;
/// `WAVE_FORMAT_IEEE_FLOAT`.
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;

/// 48 kHz stereo 32-bit float.
pub(crate) fn float_format() -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
        nChannels: 2,
        nSamplesPerSec: 48_000,
        nAvgBytesPerSec: 48_000 * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    }
}

/// One packet handed to the poll callback.
pub(crate) struct Packet<'a> {
    /// Interleaved stereo samples; `None` for a packet flagged silent (its contents are undefined
    /// and must be treated as zeros).
    pub data: Option<&'a [f32]>,
    /// Frames in the packet.
    pub frames: usize,
    /// `pu64QPCPosition`: 100 ns units since boot (0 when the driver gave none).
    pub qpc: u64,
    /// `AUDCLNT_BUFFERFLAGS_*`.
    pub flags: u32,
}

/// A started shared-mode capture client.
pub(crate) struct Capture {
    client: IAudioClient,
    capture: IAudioCaptureClient,
}

// SAFETY: the clients are created and used only on threads that joined the multithreaded
// apartment (the supervisor creates them, the audio thread polls them, the supervisor stops and
// releases them), and WASAPI's audio client objects are free-threaded. A `Capture` is used by
// one thread at a time because it is moved, never shared.
unsafe impl Send for Capture {}

impl Capture {
    /// Opens include-mode process loopback on `pid` and its process tree. Blocks up to 5 s.
    pub(crate) fn open_process_loopback(pid: u32) -> Result<Self, AudioError> {
        let client = activate_process_loopback(pid)?;
        let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        Self::start(client, flags)
    }

    /// Opens a shared-mode capture client on an endpoint (the microphone).
    pub(crate) fn open_endpoint(dev: &IMMDevice) -> Result<Self, AudioError> {
        // SAFETY: plain COM activation on a live device; no activation parameters.
        let client: IAudioClient =
            unsafe { dev.Activate(CLSCTX_ALL, None) }.ctx("IMMDevice::Activate(IAudioClient)")?;
        let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        Self::start(client, flags)
    }

    /// Opens shared-mode endpoint loopback on a render endpoint (an output device, D-50): the
    /// endpoint's whole mix, whichever process plays it, in the same 48 kHz stereo float format
    /// as every feed (the audio engine converts, `AUTOCONVERTPCM`).
    ///
    /// Accepted on every active output of the dev machine (see `hw_endpoint_format`), so there is
    /// no mix-format fallback; an endpoint that refuses the format fails here with
    /// [`AudioError::Windows`] whose context names endpoint loopback, and the supervisor logs it
    /// and tries again after 5 s.
    pub(crate) fn open_endpoint_loopback(dev: &IMMDevice) -> Result<Self, AudioError> {
        // SAFETY: plain COM activation on a live device; no activation parameters.
        let client: IAudioClient = unsafe { dev.Activate(CLSCTX_ALL, None) }
            .ctx("IMMDevice::Activate(IAudioClient) for endpoint loopback")?;
        let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        Self::start_with(
            client,
            flags,
            "IAudioClient::Initialize (endpoint loopback, 48 kHz stereo float)",
        )
    }

    fn start(client: IAudioClient, flags: u32) -> Result<Self, AudioError> {
        Self::start_with(client, flags, "IAudioClient::Initialize")
    }

    fn start_with(
        client: IAudioClient,
        flags: u32,
        init_context: &'static str,
    ) -> Result<Self, AudioError> {
        let fmt = float_format();
        // SAFETY: `fmt` is a valid WAVEFORMATEX that outlives the call; shared mode requires a
        // periodicity of 0; no session GUID.
        unsafe { client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, BUFFER_HNS, 0, &fmt, None) }
            .ctx(init_context)?;
        // SAFETY: the client is initialized.
        let capture: IAudioCaptureClient =
            unsafe { client.GetService() }.ctx("IAudioClient::GetService(IAudioCaptureClient)")?;
        // SAFETY: the client is initialized.
        unsafe { client.Start() }.ctx("IAudioClient::Start")?;
        Ok(Self { client, capture })
    }

    /// Reads every packet that is ready, calling `f` for each before releasing it.
    pub(crate) fn poll(&mut self, f: &mut dyn FnMut(Packet<'_>)) -> Result<(), HRESULT> {
        for _ in 0..MAX_PACKETS_PER_POLL {
            // SAFETY: plain call on a started capture client.
            let n = unsafe { self.capture.GetNextPacketSize() }.map_err(|e| e.code())?;
            if n == 0 {
                break;
            }
            let mut data: *mut u8 = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            let mut qpc = 0u64;
            // SAFETY: all out-pointers point to writable locals; the device position is not
            // requested.
            unsafe {
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc))
            }
            .map_err(|e| e.code())?;
            if frames == 0 {
                // AUDCLNT_S_BUFFER_EMPTY: nothing was acquired.
                break;
            }
            let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
            let samples = if silent || data.is_null() {
                None
            } else {
                // SAFETY: GetBuffer returned a buffer of `frames` frames in the format given to
                // Initialize (2 x f32 per frame, 4-byte aligned), valid until ReleaseBuffer.
                Some(unsafe { std::slice::from_raw_parts(data as *const f32, frames as usize * 2) })
            };
            f(Packet {
                data: samples,
                frames: frames as usize,
                qpc,
                flags,
            });
            // SAFETY: releases exactly the packet acquired above.
            unsafe { self.capture.ReleaseBuffer(frames) }.map_err(|e| e.code())?;
        }
        Ok(())
    }

    /// Stops the stream (before release, on the supervisor thread).
    pub(crate) fn stop(&self) {
        // SAFETY: plain call on an initialized client; failure (device gone) is harmless.
        let _ = unsafe { self.client.Stop() };
    }
}

/// Completion state shared with the handler.
#[derive(Default)]
struct Done {
    flag: Mutex<bool>,
    cv: Condvar,
}

/// Completion handler for `ActivateAudioInterfaceAsync`. `#[implement]` makes the object agile by
/// default (it answers `IAgileObject` and aggregates the free-threaded marshaler), which process
/// loopback activation requires (otherwise it fails with `E_ILLEGAL_METHOD_CALL`).
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct ActivationHandler {
    done: Arc<Done>,
}

impl IActivateAudioInterfaceCompletionHandler_Impl for ActivationHandler_Impl {
    fn ActivateCompleted(
        &self,
        _op: windows_core::Ref<IActivateAudioInterfaceAsyncOperation>,
    ) -> windows_core::Result<()> {
        let mut g = self.done.flag.lock().unwrap_or_else(|e| e.into_inner());
        *g = true;
        self.done.cv.notify_all();
        Ok(())
    }
}

fn activate_process_loopback(pid: u32) -> Result<IAudioClient, AudioError> {
    let params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };
    // The blob points at `params`, which we own: never let PropVariantClear run on this
    // PROPVARIANT (it would try to free the blob), hence ManuallyDrop.
    let pv = ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB {
                        cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                        pBlobData: &params as *const _ as *mut u8,
                    },
                },
            }),
        },
    });
    let done = Arc::new(Done::default());
    let handler: IActivateAudioInterfaceCompletionHandler =
        ActivationHandler { done: done.clone() }.into();
    // SAFETY: the device path is a static string, the IID is IAudioClient's, `pv` and `params`
    // stay alive until the operation has completed or we stop waiting (the API copies the
    // activation parameters during the call), and `handler` is an agile COM object.
    let op = unsafe {
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*pv as *const PROPVARIANT),
            &handler,
        )
    }
    .ctx("ActivateAudioInterfaceAsync")?;
    {
        let g = done.flag.lock().unwrap_or_else(|e| e.into_inner());
        let (g, _) = done
            .cv
            .wait_timeout_while(g, ACTIVATION_TIMEOUT, |d| !*d)
            .unwrap_or_else(|e| e.into_inner());
        if !*g {
            return Err(AudioError::ActivationTimeout);
        }
    }
    let mut hr = HRESULT(0);
    let mut unk: Option<IUnknown> = None;
    // SAFETY: the operation has completed; both out-pointers point to writable locals.
    unsafe { op.GetActivateResult(&mut hr, &mut unk) }.ctx("GetActivateResult")?;
    hr.ok().ctx("process loopback activation")?;
    let unk = unk.ok_or(AudioError::Windows {
        context: "process loopback activation returned no interface",
        source: E_NOINTERFACE.into(),
    })?;
    unk.cast::<IAudioClient>()
        .ctx("QueryInterface(IAudioClient)")
}
