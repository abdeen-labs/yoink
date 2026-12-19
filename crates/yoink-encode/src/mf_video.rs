// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The Media Foundation hardware H.264 encoder (async MFT, D3D11 input).
//!
//! Input release: a token is given back when the output access unit with the same pts has been
//! delivered (or when the encoder skipped that frame). With no B-frames and no look-ahead the
//! encoder has finished reading an input picture once its bitstream is out. Tracked samples are
//! not used for this: measured on the NVIDIA MFT, an input sample is released only while the
//! *next* input is processed (one frame after its output), so the last submitted texture would
//! never be released until more input arrives and a final drain could not return every token.
//!
//! The input `IMFSample` objects are still tracked samples (`MFCreateTrackedSample`), to recycle
//! them: each is armed with an `IMFAsyncCallback` that queues it for reuse once the MFT drops its
//! last reference. Each pool slot keeps the DXGI surface buffer of the texture it last carried
//! (inside the sample, nowhere else) and reuses it when the same texture comes again. A buffer is
//! never shared by two samples: putting one surface buffer into a second sample while the MFT
//! still held the first crashed the NVIDIA MFT (fail-fast 0xC0000409).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncCommonMaxBitRate, CODECAPI_AVEncCommonMeanBitRate,
    CODECAPI_AVEncCommonQualityVsSpeed, CODECAPI_AVEncCommonRateControlMode,
    CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize,
    CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVLowLatencyMode, ICodecAPI, IMFActivate,
    IMFAsyncCallback, IMFAsyncCallback_Impl, IMFAsyncResult, IMFDXGIDeviceManager, IMFMediaBuffer,
    IMFMediaEventGenerator, IMFMediaType, IMFSample, IMFShutdown, IMFTrackedSample, IMFTransform,
    MEError, METransformHaveOutput, METransformNeedInput, MF_E_NO_EVENTS_AVAILABLE,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_EVENT_FLAG_NO_WAIT,
    MF_LOW_LATENCY, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
    MF_MT_MAJOR_TYPE, MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO,
    MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES,
    MF_MT_YUV_MATRIX, MF_SA_D3D11_AWARE, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK,
    MFCreateDXGIDeviceManager, MFCreateDXGISurfaceBuffer, MFCreateMediaType, MFCreateMemoryBuffer,
    MFCreateSample, MFCreateTrackedSample, MFMediaType_Video, MFNominalRange_16_235,
    MFSampleExtension_CleanPoint, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_END_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFVideoFormat_H264, MFVideoFormat_NV12,
    MFVideoInterlace_Progressive, MFVideoPrimaries_BT709, MFVideoTransFunc_709,
    MFVideoTransferMatrix_BT709, eAVEncCommonRateControlMode_CBR,
    eAVEncCommonRateControlMode_PeakConstrainedVBR, eAVEncH264VProfile_High,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, IUnknown, Interface, Ref, implement};
use yoink_media::{HNS_PER_SEC, Hns};
use yoink_win::{GpuDevice, MfGuard};

use crate::annexb::{
    extract_sequence_header, insert_sequence_header, inspect_access_unit, write_sequence_header,
};
use crate::error::{Ctx, EncodeError};
use crate::mf::{get_blob, pack2};
use crate::stats::{LatencyWindow, qpc_freq, qpc_now, ticks_to_us};
use crate::video::{
    Candidate, EncodedFrame, EncoderInfo, EncoderStats, RateControl, SubmitResult, VideoEncoder,
    VideoEncoderConfig,
};

/// Largest number of input samples that may be in flight at once. The NVIDIA MFT keeps a few;
/// beyond this `try_submit` answers `NotReady`.
const MAX_POOL: usize = 64;
/// Initial pool size (grown on demand up to [`MAX_POOL`]).
const INITIAL_POOL: usize = 8;
/// Seconds without an input request (while frames are offered) before `Stalled`.
const STALL_SECS: i64 = 2;
/// Seconds of submitted frames without a keyframe before one is forced.
const FORCE_KEY_SECS: u32 = 2;

/// An `IMFSample` that may cross threads (Media Foundation samples are free-threaded).
struct SendSample(IMFSample);
// SAFETY: IMFSample objects created by MFCreateTrackedSample are free-threaded COM objects
// (MTA); they are only handed from the MF callback thread to the encoder's thread through a
// mutex.
unsafe impl Send for SendSample {}

/// Samples the MFT has released, waiting for the next `pump`.
struct ReturnQueue {
    state: Mutex<ReturnState>,
}

struct ReturnState {
    /// After the encoder is dropped, returned samples are simply released.
    closed: bool,
    returned: Vec<(u32, SendSample)>,
}

impl ReturnQueue {
    fn push(&self, slot: u32, sample: IMFSample) {
        let mut s = match self.state.lock() {
            Ok(s) => s,
            Err(p) => p.into_inner(),
        };
        if s.closed {
            drop(s);
            drop(sample);
            return;
        }
        s.returned.push((slot, SendSample(sample)));
    }
}

/// Allocator callback of one pool slot. Runs on a Media Foundation work-queue thread when the
/// tracked sample's last outside reference is released.
#[implement(IMFAsyncCallback)]
struct SampleReturn {
    queue: Arc<ReturnQueue>,
    slot: u32,
}

impl IMFAsyncCallback_Impl for SampleReturn_Impl {
    fn GetParameters(&self, _flags: *mut u32, _queue: *mut u32) -> windows::core::Result<()> {
        // Optional; E_NOTIMPL selects the default work queue.
        Err(windows::Win32::Foundation::E_NOTIMPL.into())
    }

    fn Invoke(&self, result: Ref<IMFAsyncResult>) -> windows::core::Result<()> {
        let result = result.ok()?;
        // SAFETY: `result` is the live async result passed by the tracked sample; its object
        // is the sample itself.
        let object: IUnknown = unsafe { result.GetObject() }?;
        let sample: IMFSample = object.cast()?;
        self.queue.push(self.slot, sample);
        Ok(())
    }
}

/// One input sample of the pool.
struct Slot {
    /// `None` while the MFT holds the sample.
    sample: Option<IMFSample>,
    callback: IMFAsyncCallback,
    /// The texture the sample's (only) buffer wraps. Holding the texture keeps its address from
    /// being reused by another texture while it serves as the cache key. The buffer itself is
    /// only referenced by the sample: a tracked sample is not returned while anyone else holds
    /// one of its buffers.
    texture: Option<ID3D11Texture2D>,
}

/// A submitted frame waiting for its output.
#[derive(Clone, Copy, Debug)]
struct Pending {
    pts: Hns,
    token: u32,
    submit_qpc: i64,
}

/// The COM objects that must outlive the encoder by a second (D-09).
struct ComParts {
    transform: IMFTransform,
    events: IMFMediaEventGenerator,
    codec: Option<ICodecAPI>,
    activate: IMFActivate,
    /// Kept alive for the MFT, which was given the raw pointer.
    _dev_manager: IMFDXGIDeviceManager,
}

/// Everything parked on the release thread.
struct Parked {
    _com: ComParts,
    _pool: Vec<Slot>,
    _out_sample: Option<(IMFSample, IMFMediaBuffer)>,
    _mf: Option<MfGuard>,
}
// SAFETY: the parked objects are free-threaded Media Foundation / D3D11 COM objects; after the
// move nothing else references them, so dropping them on the helper thread is sound.
unsafe impl Send for Parked {}

/// The Media Foundation H.264 encoder.
pub(crate) struct MfH264Encoder {
    info: EncoderInfo,
    com: Option<ComParts>,
    mf: Option<MfGuard>,
    queue: Arc<ReturnQueue>,
    pool: Vec<Slot>,
    returned_scratch: Vec<(u32, SendSample)>,
    fps: u32,
    frame_duration: Hns,
    provides_samples: bool,
    out_sample: Option<(IMFSample, IMFMediaBuffer)>,
    out_size: u32,
    need_input: u32,
    have_output: u32,
    pending: VecDeque<Pending>,
    seq_header: Vec<u8>,
    au_scratch: Vec<u8>,
    freq: i64,
    last_need_input_qpc: i64,
    stalled_ms: Option<u64>,
    frames_since_key: u32,
    force_key: bool,
    latency: LatencyWindow,
    submitted: u64,
    encoded: u64,
    not_ready: u64,
    keyframe_flag_mismatch: u64,
    time_mismatch: u64,
    dropped_by_encoder: u64,
    header_inserted: u64,
}

// SAFETY: every COM object held is a free-threaded Media Foundation / D3D11 object created in
// the MTA. The encoder is used by one thread at a time (`&mut self`); the only state shared with
// other threads is the `ReturnQueue`, which is behind a mutex.
unsafe impl Send for MfH264Encoder {}

fn set_u32(t: &IMFMediaType, key: &GUID, v: u32) -> Result<(), EncodeError> {
    // SAFETY: `t` is a live media type; `key` is a valid GUID.
    unsafe { t.SetUINT32(key, v) }.ctx("IMFMediaType::SetUINT32")
}

fn set_u64(t: &IMFMediaType, key: &GUID, v: u64) -> Result<(), EncodeError> {
    // SAFETY: as in `set_u32`.
    unsafe { t.SetUINT64(key, v) }.ctx("IMFMediaType::SetUINT64")
}

fn set_guid(t: &IMFMediaType, key: &GUID, v: &GUID) -> Result<(), EncodeError> {
    // SAFETY: as in `set_u32`; `v` is a valid GUID.
    unsafe { t.SetGUID(key, v) }.ctx("IMFMediaType::SetGUID")
}

fn video_type(
    subtype: &GUID,
    cfg: &VideoEncoderConfig,
    color: bool,
) -> Result<IMFMediaType, EncodeError> {
    // SAFETY: plain factory call.
    let t = unsafe { MFCreateMediaType() }.ctx("MFCreateMediaType")?;
    set_guid(&t, &MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    set_guid(&t, &MF_MT_SUBTYPE, subtype)?;
    set_u64(&t, &MF_MT_FRAME_SIZE, pack2(cfg.width, cfg.height))?;
    set_u64(&t, &MF_MT_FRAME_RATE, pack2(cfg.fps, 1))?;
    set_u64(&t, &MF_MT_PIXEL_ASPECT_RATIO, pack2(1, 1))?;
    set_u32(
        &t,
        &MF_MT_INTERLACE_MODE,
        MFVideoInterlace_Progressive.0 as u32,
    )?;
    if color {
        set_u32(&t, &MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        set_u32(&t, &MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        set_u32(&t, &MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        set_u32(
            &t,
            &MF_MT_VIDEO_NOMINAL_RANGE,
            MFNominalRange_16_235.0 as u32,
        )?;
    }
    Ok(t)
}

/// The `ICodecAPI` properties this encoder sets, with their names for logging.
fn codec_props(cfg: &VideoEncoderConfig) -> Vec<(&'static str, GUID, VARIANT)> {
    let mode = match cfg.rate_control {
        RateControl::Vbr => eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32,
        RateControl::Cbr => eAVEncCommonRateControlMode_CBR.0 as u32,
    };
    let mut v = vec![
        (
            "AVEncCommonRateControlMode",
            CODECAPI_AVEncCommonRateControlMode,
            VARIANT::from(mode),
        ),
        (
            "AVEncCommonMeanBitRate",
            CODECAPI_AVEncCommonMeanBitRate,
            VARIANT::from(cfg.bitrate_bps),
        ),
    ];
    if cfg.rate_control == RateControl::Vbr {
        v.push((
            "AVEncCommonMaxBitRate",
            CODECAPI_AVEncCommonMaxBitRate,
            VARIANT::from(peak_bitrate(cfg.bitrate_bps)),
        ));
    }
    v.extend([
        (
            "AVEncMPVGOPSize",
            CODECAPI_AVEncMPVGOPSize,
            VARIANT::from(cfg.fps),
        ),
        (
            "AVEncMPVDefaultBPictureCount",
            CODECAPI_AVEncMPVDefaultBPictureCount,
            VARIANT::from(0u32),
        ),
        (
            "AVLowLatencyMode",
            CODECAPI_AVLowLatencyMode,
            VARIANT::from(true),
        ),
        (
            "AVEncCommonQualityVsSpeed",
            CODECAPI_AVEncCommonQualityVsSpeed,
            VARIANT::from(cfg.preset.quality_vs_speed()),
        ),
    ]);
    v
}

/// 1.5 x mean, saturating.
pub(crate) fn peak_bitrate(mean: u32) -> u32 {
    (mean as u64 * 3 / 2).min(u32::MAX as u64) as u32
}

impl MfH264Encoder {
    /// Opens and configures one candidate. On error the partially configured MFT is shut down
    /// by the caller dropping it (no frames were submitted, so the D-09 delay is not needed).
    pub(crate) fn open(
        cand: &Candidate,
        gpu: &GpuDevice,
        cfg: &VideoEncoderConfig,
        mf: MfGuard,
    ) -> Result<Self, EncodeError> {
        let activate = cand.activate.clone();
        // SAFETY: `activate` is a live activation object from MFTEnumEx.
        let transform: IMFTransform =
            unsafe { activate.ActivateObject() }.ctx("IMFActivate::ActivateObject")?;
        let result = Self::configure(&cand.info, &activate, &transform, gpu, cfg, mf);
        if result.is_err() {
            // SAFETY: the activation object created the MFT; shutting it down releases the
            // driver session of the failed attempt.
            let _ = unsafe { activate.ShutdownObject() };
        }
        result
    }

    fn configure(
        info: &EncoderInfo,
        activate: &IMFActivate,
        transform: &IMFTransform,
        gpu: &GpuDevice,
        cfg: &VideoEncoderConfig,
        mf: MfGuard,
    ) -> Result<Self, EncodeError> {
        // SAFETY: `transform` is a live MFT.
        let attrs = unsafe { transform.GetAttributes() }.ctx("IMFTransform::GetAttributes")?;
        // SAFETY: `attrs` is live; the key is a valid GUID.
        let is_async = unsafe { attrs.GetUINT32(&MF_TRANSFORM_ASYNC) }.unwrap_or(0);
        if is_async == 0 {
            return Err(EncodeError::Message(
                "MFT is not asynchronous (MF_TRANSFORM_ASYNC is not set)".into(),
            ));
        }
        // SAFETY: as above.
        unsafe { attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1) }
            .ctx("SetUINT32(MF_TRANSFORM_ASYNC_UNLOCK)")?;
        // SAFETY: as above.
        if let Err(e) = unsafe { attrs.SetUINT32(&MF_LOW_LATENCY, 1) } {
            log::warn!("{}: MF_LOW_LATENCY not accepted: {e}", info.name);
        }
        // SAFETY: as above.
        let d3d11_aware = unsafe { attrs.GetUINT32(&MF_SA_D3D11_AWARE) }.unwrap_or(0);
        if d3d11_aware == 0 {
            log::warn!("{}: MF_SA_D3D11_AWARE is not set", info.name);
        }

        let mut reset_token = 0u32;
        let mut mgr: Option<IMFDXGIDeviceManager> = None;
        // SAFETY: both out-pointers point to locals.
        unsafe { MFCreateDXGIDeviceManager(&mut reset_token, &mut mgr) }
            .ctx("MFCreateDXGIDeviceManager")?;
        let dev_manager = mgr.ok_or_else(|| {
            EncodeError::Message("MFCreateDXGIDeviceManager returned no manager".into())
        })?;
        // SAFETY: `dev_manager` is live; `gpu.device` is a live D3D11 device with video support
        // and multithread protection; the token is the one MFCreateDXGIDeviceManager returned.
        unsafe { dev_manager.ResetDevice(&gpu.device, reset_token) }
            .ctx("IMFDXGIDeviceManager::ResetDevice")?;
        // SAFETY: the message parameter is the IMFDXGIDeviceManager pointer, which stays alive
        // (we keep `dev_manager`) for the MFT's lifetime; the MFT AddRefs it.
        unsafe {
            transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, dev_manager.as_raw() as usize)
        }
        .ctx("ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER)")?;

        let codec: Option<ICodecAPI> = transform.cast().ok();
        let props = codec_props(cfg);
        match &codec {
            Some(api) => {
                for (name, key, value) in &props {
                    // SAFETY: `api` is live; `key` and `value` outlive the call.
                    if let Err(e) = unsafe { api.SetValue(key, value) } {
                        log::warn!(
                            "{}: ICodecAPI {name} = {value} not accepted: {e}",
                            info.name
                        );
                    }
                }
            }
            None => log::warn!("{}: no ICodecAPI; using media type values only", info.name),
        }

        let out_type = video_type(&MFVideoFormat_H264, cfg, true)?;
        set_u32(&out_type, &MF_MT_AVG_BITRATE, cfg.bitrate_bps)?;
        set_u32(
            &out_type,
            &MF_MT_MPEG2_PROFILE,
            eAVEncH264VProfile_High.0 as u32,
        )?;
        // SAFETY: `transform` and `out_type` are live.
        unsafe { transform.SetOutputType(0, &out_type, 0) }.ctx("IMFTransform::SetOutputType")?;

        let in_type = video_type(&MFVideoFormat_NV12, cfg, true)?;
        // SAFETY: `transform` and `in_type` are live.
        if let Err(e) = unsafe { transform.SetInputType(0, &in_type, 0) } {
            log::warn!(
                "{}: NV12 input type with color tags refused ({e}); retrying without",
                info.name
            );
            let plain = video_type(&MFVideoFormat_NV12, cfg, false)?;
            // SAFETY: as above.
            unsafe { transform.SetInputType(0, &plain, 0) }.ctx("IMFTransform::SetInputType")?;
        }

        if let Some(api) = &codec {
            for (name, key, wanted) in &props {
                // SAFETY: `api` is live; `key` outlives the call.
                match unsafe { api.GetValue(key) } {
                    Ok(v) if v == *wanted => {
                        log::info!("{}: {name} = {v}", info.name);
                    }
                    Ok(v) => log::info!("{}: {name} = {v} (requested {wanted})", info.name),
                    Err(e) => log::info!("{}: {name} not readable ({e})", info.name),
                }
            }
        }

        // SAFETY: `transform` is live and its output type is set.
        let osi =
            unsafe { transform.GetOutputStreamInfo(0) }.ctx("IMFTransform::GetOutputStreamInfo")?;
        let provides_samples = osi.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;

        // SAFETY: plain messages to a configured MFT.
        unsafe { transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0) }
            .ctx("ProcessMessage(NOTIFY_BEGIN_STREAMING)")?;
        // SAFETY: as above.
        unsafe { transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0) }
            .ctx("ProcessMessage(NOTIFY_START_OF_STREAM)")?;

        let events: IMFMediaEventGenerator = transform
            .cast()
            .ctx("IMFTransform as IMFMediaEventGenerator")?;

        let queue = Arc::new(ReturnQueue {
            state: Mutex::new(ReturnState {
                closed: false,
                returned: Vec::with_capacity(MAX_POOL),
            }),
        });

        let mut enc = Self {
            info: info.clone(),
            com: Some(ComParts {
                transform: transform.clone(),
                events,
                codec,
                activate: activate.clone(),
                _dev_manager: dev_manager,
            }),
            mf: Some(mf),
            queue,
            pool: Vec::with_capacity(MAX_POOL),
            returned_scratch: Vec::with_capacity(MAX_POOL),
            fps: cfg.fps,
            frame_duration: HNS_PER_SEC / cfg.fps as Hns,
            provides_samples,
            out_sample: None,
            out_size: osi.cbSize,
            need_input: 0,
            have_output: 0,
            pending: VecDeque::with_capacity(MAX_POOL * 2),
            seq_header: Vec::with_capacity(256),
            au_scratch: Vec::new(),
            freq: qpc_freq(),
            last_need_input_qpc: qpc_now(),
            stalled_ms: None,
            frames_since_key: 0,
            force_key: false,
            latency: LatencyWindow::new(1_000_000, 1024),
            submitted: 0,
            encoded: 0,
            not_ready: 0,
            keyframe_flag_mismatch: 0,
            time_mismatch: 0,
            dropped_by_encoder: 0,
            header_inserted: 0,
        };
        enc.refresh_sequence_header();
        log::info!(
            "{}: provides output samples: {provides_samples}, D3D11 aware: {}, sequence header \
             in output type: {} bytes",
            info.name,
            d3d11_aware != 0,
            enc.seq_header.len()
        );
        for _ in 0..INITIAL_POOL {
            enc.add_slot()?;
        }
        Ok(enc)
    }

    fn com(&self) -> &ComParts {
        // `com` is only `None` inside `Drop`.
        self.com.as_ref().expect("encoder already shut down")
    }

    fn add_slot(&mut self) -> Result<(), EncodeError> {
        // SAFETY: plain factory call.
        let tracked: IMFTrackedSample =
            unsafe { MFCreateTrackedSample() }.ctx("MFCreateTrackedSample")?;
        let sample: IMFSample = tracked.cast().ctx("IMFTrackedSample as IMFSample")?;
        let callback: IMFAsyncCallback = SampleReturn {
            queue: self.queue.clone(),
            slot: self.pool.len() as u32,
        }
        .into();
        self.pool.push(Slot {
            sample: Some(sample),
            callback,
            texture: None,
        });
        Ok(())
    }

    /// Re-reads `MF_MT_MPEG_SEQUENCE_HEADER` from the current output type into `seq_header`
    /// (normalized to SPS + PPS with four-byte start codes). Keeps the old header if the type
    /// has none.
    fn refresh_sequence_header(&mut self) {
        // SAFETY: the transform is live and has an output type.
        let Ok(t) = (unsafe { self.com().transform.GetOutputCurrentType(0) }) else {
            return;
        };
        if let Some(blob) = get_blob(&t, &MF_MT_MPEG_SEQUENCE_HEADER) {
            let mut hdr = Vec::with_capacity(blob.len() + 8);
            if extract_sequence_header(&blob, &mut hdr) {
                self.seq_header = hdr;
            } else {
                log::warn!(
                    "{}: MF_MT_MPEG_SEQUENCE_HEADER ({} bytes) has no SPS + PPS",
                    self.info.name,
                    blob.len()
                );
            }
        }
    }

    /// A free pool slot, preferring one whose buffer already wraps `texture`, then an unused
    /// slot (avoiding evicting a cached surface buffer), then any free slot. Grows the pool up
    /// to [`MAX_POOL`]; `None` if every slot is held by the MFT.
    fn free_slot(&mut self, texture: &ID3D11Texture2D) -> Result<Option<usize>, EncodeError> {
        let raw = texture.as_raw();
        if let Some(i) = self.pool.iter().position(|s| {
            s.sample.is_some() && s.texture.as_ref().is_some_and(|t| t.as_raw() == raw)
        }) {
            return Ok(Some(i));
        }
        self.drain_returns();
        let mut empty = None;
        let mut any = None;
        for (i, s) in self.pool.iter().enumerate() {
            if s.sample.is_some() {
                if s.texture.as_ref().is_some_and(|t| t.as_raw() == raw) {
                    return Ok(Some(i));
                }
                if s.texture.is_none() {
                    empty.get_or_insert(i);
                } else {
                    any.get_or_insert(i);
                }
            }
        }
        if let Some(i) = empty {
            return Ok(Some(i));
        }
        if any.is_none() && self.pool.len() < MAX_POOL {
            self.add_slot()?;
            any = Some(self.pool.len() - 1);
        }
        Ok(any)
    }

    /// Makes the sample of `slot` carry `texture`: reuses the slot's buffer when it already
    /// wraps that texture, otherwise wraps the texture in a new DXGI surface buffer.
    fn attach(
        &mut self,
        slot: usize,
        sample: &IMFSample,
        texture: &ID3D11Texture2D,
    ) -> Result<(), EncodeError> {
        let s = &mut self.pool[slot];
        if s.texture
            .as_ref()
            .is_some_and(|t| t.as_raw() == texture.as_raw())
        {
            return Ok(());
        }
        // SAFETY: `texture` is a live D3D11 texture on the encoder's device; subresource 0 is
        // the whole NV12 surface.
        let buffer = unsafe { MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, texture, 0, false) }
            .ctx("MFCreateDXGISurfaceBuffer")?;
        // SAFETY: `buffer` is live. A DXGI surface buffer reports length 0 until set; the MFT
        // reads the texture, not the bytes, but some MFTs check the length.
        if let Ok(max) = unsafe { buffer.GetMaxLength() } {
            // SAFETY: as above.
            let _ = unsafe { buffer.SetCurrentLength(max) };
        }
        // SAFETY: `sample` is a live tracked sample not held by the MFT; `buffer` is live.
        unsafe { sample.RemoveAllBuffers() }.ctx("IMFSample::RemoveAllBuffers")?;
        // SAFETY: as above.
        unsafe { sample.AddBuffer(&buffer) }.ctx("IMFSample::AddBuffer")?;
        s.texture = Some(texture.clone());
        Ok(())
    }

    /// Takes every pending event off the MFT's queue without blocking: counts input requests
    /// and output notifications. Outputs are processed by `pump`.
    fn poll_events(&mut self) -> Result<(), EncodeError> {
        loop {
            // SAFETY: the event generator is live; NO_WAIT never blocks.
            let ev = match unsafe { self.com().events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(ev) => ev,
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(()),
                Err(e) => return Err(EncodeError::win("IMFMediaEventGenerator::GetEvent", e)),
            };
            // SAFETY: `ev` is a live event.
            let ty = unsafe { ev.GetType() }.ctx("IMFMediaEvent::GetType")?;
            // SAFETY: as above.
            let status = unsafe { ev.GetStatus() }.ctx("IMFMediaEvent::GetStatus")?;
            if status.is_err() {
                return Err(EncodeError::win("encoder event", status.into()));
            }
            if ty == METransformNeedInput.0 as u32 {
                self.need_input += 1;
                self.last_need_input_qpc = qpc_now();
                self.stalled_ms = None;
            } else if ty == METransformHaveOutput.0 as u32 {
                self.have_output += 1;
            } else if ty == MEError.0 as u32 {
                return Err(EncodeError::Message("encoder reported MEError".into()));
            }
        }
    }

    /// Puts input samples the MFT has released back into the pool.
    fn drain_returns(&mut self) {
        {
            let mut s = match self.queue.state.lock() {
                Ok(s) => s,
                Err(p) => p.into_inner(),
            };
            // Swap so no sample is released (which could re-enter the callback) under the lock.
            std::mem::swap(&mut s.returned, &mut self.returned_scratch);
        }
        for (slot, SendSample(sample)) in self.returned_scratch.drain(..) {
            let Some(s) = self.pool.get_mut(slot as usize) else {
                continue;
            };
            if s.sample.is_none() {
                s.sample = Some(sample);
            }
        }
    }

    fn ensure_out_sample(&mut self) -> Result<IMFSample, EncodeError> {
        if let Some((s, _)) = &self.out_sample {
            return Ok(s.clone());
        }
        let size = self.out_size.max(1 << 20);
        // SAFETY: plain factory calls; the buffer is attached to the sample.
        let sample = unsafe { MFCreateSample() }.ctx("MFCreateSample")?;
        // SAFETY: as above.
        let buffer = unsafe { MFCreateMemoryBuffer(size) }.ctx("MFCreateMemoryBuffer")?;
        // SAFETY: both are live.
        unsafe { sample.AddBuffer(&buffer) }.ctx("IMFSample::AddBuffer")?;
        self.out_sample = Some((sample.clone(), buffer));
        Ok(sample)
    }

    /// One `ProcessOutput` call. Returns the output sample, or `None` if the MFT had nothing.
    fn process_output_once(&mut self) -> Result<Option<IMFSample>, EncodeError> {
        for attempt in 0..2 {
            let given = if self.provides_samples {
                None
            } else {
                let s = self.ensure_out_sample()?;
                if let Some((_, b)) = &self.out_sample {
                    // SAFETY: `b` is live.
                    let _ = unsafe { b.SetCurrentLength(0) };
                }
                Some(s)
            };
            let mut buf = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: std::mem::ManuallyDrop::new(given),
                dwStatus: 0,
                pEvents: std::mem::ManuallyDrop::new(None),
            }];
            let mut status = 0u32;
            // SAFETY: `buf` is a valid one-element array; ownership of any sample and event
            // collection it holds afterwards is taken back below.
            let r = unsafe { self.com().transform.ProcessOutput(0, &mut buf, &mut status) };
            let [b] = buf;
            let sample = std::mem::ManuallyDrop::into_inner(b.pSample);
            // Release the event collection the MFT may attach (vidyaclips finding).
            drop(std::mem::ManuallyDrop::into_inner(b.pEvents));
            match r {
                Ok(()) => return Ok(sample),
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE && attempt == 0 => {
                    self.renegotiate_output()?;
                }
                Err(e) => return Err(EncodeError::win("IMFTransform::ProcessOutput", e)),
            }
        }
        Ok(None)
    }

    fn renegotiate_output(&mut self) -> Result<(), EncodeError> {
        log::info!(
            "{}: output stream change; re-selecting output type",
            self.info.name
        );
        let t = {
            let tr = &self.com().transform;
            // SAFETY: the transform is live.
            let t = unsafe { tr.GetOutputAvailableType(0, 0) }
                .ctx("IMFTransform::GetOutputAvailableType")?;
            // SAFETY: as above.
            unsafe { tr.SetOutputType(0, &t, 0) }.ctx("IMFTransform::SetOutputType (change)")?;
            // SAFETY: as above.
            unsafe { tr.GetOutputStreamInfo(0) }.ctx("IMFTransform::GetOutputStreamInfo")?
        };
        self.provides_samples = t.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
        if t.cbSize > self.out_size {
            self.out_sample = None;
        }
        self.out_size = t.cbSize;
        self.refresh_sequence_header();
        Ok(())
    }

    /// Delivers one output sample to `on_frame`.
    fn deliver(
        &mut self,
        sample: &IMFSample,
        on_frame: &mut dyn FnMut(EncodedFrame<'_>),
        on_release: &mut dyn FnMut(u32),
    ) -> Result<(), EncodeError> {
        let now = qpc_now();
        // SAFETY: `sample` is a live output sample.
        let out_time = unsafe { sample.GetSampleTime() }.ok();
        // Match the output to the oldest submitted frame with that time; frames before it were
        // dropped by the encoder, which no longer needs their textures either.
        let pending = match out_time {
            Some(t) if self.pending.iter().any(|p| p.pts == t) => {
                while let Some(p) = self.pending.front() {
                    if p.pts == t {
                        break;
                    }
                    on_release(p.token);
                    self.pending.pop_front();
                    self.dropped_by_encoder += 1;
                }
                self.pending.pop_front()
            }
            _ => {
                if self.time_mismatch == 0 {
                    log::warn!(
                        "{}: output sample time {out_time:?} matches no submitted frame; using \
                         submission order",
                        self.info.name
                    );
                }
                self.time_mismatch += 1;
                self.pending.pop_front()
            }
        };
        let pts = pending.map_or_else(|| out_time.unwrap_or(0), |p| p.pts);
        if let Some(p) = pending {
            let lat = ticks_to_us(now - p.submit_qpc, self.freq);
            self.latency.record(self.qpc_us(now), lat);
        }

        // SAFETY: `sample` is live.
        let clean_point = unsafe { sample.GetUINT32(&MFSampleExtension_CleanPoint) }
            .map(|v| v != 0)
            .unwrap_or(false);
        // SAFETY: `sample` is live. For a single-buffer sample this returns that buffer
        // without copying.
        let buffer =
            unsafe { sample.ConvertToContiguousBuffer() }.ctx("ConvertToContiguousBuffer")?;
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        // SAFETY: `buffer` is live; the out-pointers point to locals. Unlocked below.
        unsafe { buffer.Lock(&mut ptr, None, Some(&mut len)) }.ctx("IMFMediaBuffer::Lock")?;
        let data: &[u8] = if ptr.is_null() || len == 0 {
            &[]
        } else {
            // SAFETY: while locked, `ptr` points to `len` readable bytes; `data` is not used
            // after the Unlock below.
            unsafe { std::slice::from_raw_parts(ptr, len as usize) }
        };
        let head = inspect_access_unit(data);
        let keyframe = head.has_idr;
        if keyframe != clean_point {
            if self.keyframe_flag_mismatch < 5 {
                log::warn!(
                    "{}: CleanPoint {clean_point} but IDR in bitstream {keyframe} (pts {pts}); \
                     trusting the bitstream",
                    self.info.name
                );
            }
            self.keyframe_flag_mismatch += 1;
        }
        if keyframe {
            self.frames_since_key = 0;
            self.force_key = false;
        }
        if keyframe
            && head.sps_pps_before_idr
            && let (Some(sps), Some(pps)) = (head.sps, head.pps)
        {
            // Keep the newest in-band header for keyframes that might lack one.
            write_sequence_header(sps, pps, &mut self.au_scratch);
            if !self.au_scratch.is_empty() && self.au_scratch != self.seq_header {
                std::mem::swap(&mut self.au_scratch, &mut self.seq_header);
            }
            on_frame(EncodedFrame {
                pts,
                keyframe,
                data,
            });
        } else if keyframe && !self.seq_header.is_empty() {
            let mut out = std::mem::take(&mut self.au_scratch);
            insert_sequence_header(data, &self.seq_header, &mut out);
            self.header_inserted += 1;
            on_frame(EncodedFrame {
                pts,
                keyframe,
                data: &out,
            });
            self.au_scratch = out;
        } else {
            if keyframe {
                log::warn!(
                    "{}: keyframe without SPS/PPS and no sequence header known",
                    self.info.name
                );
            }
            on_frame(EncodedFrame {
                pts,
                keyframe,
                data,
            });
        }
        // SAFETY: balances the Lock above.
        unsafe { buffer.Unlock() }.ctx("IMFMediaBuffer::Unlock")?;
        self.encoded += 1;
        if let Some(p) = pending {
            on_release(p.token);
        }
        Ok(())
    }

    /// Prepares the pool sample of `slot` to carry `texture` at `pts` and gives it to the MFT.
    fn feed(
        &mut self,
        slot: usize,
        sample: &IMFSample,
        texture: &ID3D11Texture2D,
        pts: Hns,
    ) -> Result<(), EncodeError> {
        self.attach(slot, sample, texture)?;
        // SAFETY: `sample` is a live tracked sample not held by the MFT.
        unsafe { sample.SetSampleTime(pts) }.ctx("IMFSample::SetSampleTime")?;
        // SAFETY: as above.
        unsafe { sample.SetSampleDuration(self.frame_duration) }
            .ctx("IMFSample::SetSampleDuration")?;
        let tracked: IMFTrackedSample = sample.cast().ctx("IMFSample as IMFTrackedSample")?;
        // SAFETY: the callback is a live IMFAsyncCallback owned by the slot; no state object.
        unsafe { tracked.SetAllocator(&self.pool[slot].callback, None::<&IUnknown>) }
            .ctx("IMFTrackedSample::SetAllocator")?;
        drop(tracked);
        if self.force_key {
            if let Some(api) = &self.com().codec {
                // SAFETY: `api` is live; the VARIANT outlives the call.
                let r = unsafe {
                    api.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32))
                };
                match r {
                    Ok(()) => log::info!(
                        "{}: no keyframe for {} frames; forcing one",
                        self.info.name,
                        self.frames_since_key
                    ),
                    Err(e) => {
                        log::warn!("{}: AVEncVideoForceKeyFrame failed: {e}", self.info.name)
                    }
                }
            }
            self.force_key = false;
            self.frames_since_key = 0;
        }
        // SAFETY: the transform is live and has an input credit.
        unsafe { self.com().transform.ProcessInput(0, sample, 0) }.ctx("IMFTransform::ProcessInput")
    }

    fn qpc_us(&self, qpc: i64) -> i64 {
        (qpc as i128 * 1_000_000 / self.freq as i128) as i64
    }

    /// Diagnostic counters beyond [`EncoderStats`], for logs and tests.
    pub(crate) fn diagnostics(&self) -> String {
        format!(
            "keyframe flag mismatches {}, output time mismatches {}, frames dropped by encoder \
             {}, sequence headers inserted {}, input pool {}",
            self.keyframe_flag_mismatch,
            self.time_mismatch,
            self.dropped_by_encoder,
            self.header_inserted,
            self.pool.len()
        )
    }
}

impl VideoEncoder for MfH264Encoder {
    fn info(&self) -> &EncoderInfo {
        &self.info
    }

    fn try_submit(
        &mut self,
        texture: &ID3D11Texture2D,
        token: u32,
        pts: Hns,
    ) -> Result<SubmitResult, EncodeError> {
        if self.need_input == 0 {
            self.poll_events()?;
        }
        if self.need_input == 0 {
            self.not_ready += 1;
            let idle = qpc_now() - self.last_need_input_qpc;
            if idle > STALL_SECS * self.freq {
                self.stalled_ms = Some(ticks_to_us(idle, self.freq) as u64 / 1000);
            }
            return Ok(SubmitResult::NotReady);
        }
        let Some(slot) = self.free_slot(texture)? else {
            self.not_ready += 1;
            return Ok(SubmitResult::NotReady);
        };
        let sample = self.pool[slot]
            .sample
            .take()
            .expect("free slot has a sample");
        match self.feed(slot, &sample, texture, pts) {
            Ok(()) => {
                self.need_input -= 1;
                // Drop our reference: the MFT owns the sample until the callback returns it.
                drop(sample);
                self.pending.push_back(Pending {
                    pts,
                    token,
                    submit_qpc: qpc_now(),
                });
                self.submitted += 1;
                self.frames_since_key += 1;
                if self.frames_since_key >= FORCE_KEY_SECS * self.fps {
                    self.force_key = true;
                }
                Ok(SubmitResult::Accepted)
            }
            Err(e) => {
                // The sample stays in the pool. Its allocator may still be armed; the callback
                // then returns it again when it is finally released, which is harmless.
                self.pool[slot].sample = Some(sample);
                Err(e)
            }
        }
    }

    fn pump(
        &mut self,
        on_frame: &mut dyn FnMut(EncodedFrame<'_>),
        on_release: &mut dyn FnMut(u32),
    ) -> Result<(), EncodeError> {
        self.poll_events()?;
        while self.have_output > 0 {
            self.have_output -= 1;
            if let Some(sample) = self.process_output_once()? {
                self.deliver(&sample, on_frame, on_release)?;
            }
        }
        self.drain_returns();
        if let Some(ms) = self.stalled_ms {
            return Err(EncodeError::Stalled { ms });
        }
        Ok(())
    }

    fn stats(&self) -> EncoderStats {
        let (avg, max) = self.latency.summary(self.qpc_us(qpc_now()));
        EncoderStats {
            submitted: self.submitted,
            encoded: self.encoded,
            not_ready: self.not_ready,
            latency_avg_us: avg,
            latency_max_us: max,
        }
    }
}

impl Drop for MfH264Encoder {
    fn drop(&mut self) {
        log::info!("{}: shutting down ({})", self.info.name, self.diagnostics());
        let Some(com) = self.com.take() else {
            return;
        };
        // SAFETY: plain messages / shutdown calls on live objects; errors are irrelevant here.
        unsafe {
            let _ = com
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = com
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            if let Ok(sd) = com.transform.cast::<IMFShutdown>() {
                let _ = sd.Shutdown();
            }
            let _ = com.activate.ShutdownObject();
        }
        {
            let mut s = match self.queue.state.lock() {
                Ok(s) => s,
                Err(p) => p.into_inner(),
            };
            s.closed = true;
            // Moved out and dropped after the lock is released.
            std::mem::swap(&mut s.returned, &mut self.returned_scratch);
        }
        self.returned_scratch.clear();
        let parked = Parked {
            _com: com,
            _pool: std::mem::take(&mut self.pool),
            _out_sample: self.out_sample.take(),
            _mf: self.mf.take(),
        };
        // D-09: the NVIDIA driver can still run a queued work item after Shutdown; keep the
        // last references alive for a second on a helper thread so the caller never waits.
        let spawned = std::thread::Builder::new()
            .name("yoink-encoder-release".into())
            .spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(1));
                drop(parked);
            });
        if let Err(e) = spawned {
            // Without a thread, leaking is safer than releasing early.
            log::warn!("encoder release thread failed to start ({e}); leaking the encoder");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_is_one_and_a_half_mean() {
        assert_eq!(peak_bitrate(20_000_000), 30_000_000);
        assert_eq!(peak_bitrate(u32::MAX), u32::MAX);
    }

    #[test]
    fn codec_props_follow_config() {
        let mut cfg = VideoEncoderConfig {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_bps: 20_000_000,
            rate_control: RateControl::Vbr,
            preset: crate::EncoderPreset::Quality,
            vendor: crate::VendorPreference::Auto,
        };
        let p = codec_props(&cfg);
        let get =
            |p: &[(&str, GUID, VARIANT)], n: &str| p.iter().find(|x| x.0 == n).map(|x| x.2.clone());
        assert_eq!(
            get(&p, "AVEncCommonRateControlMode"),
            Some(VARIANT::from(1u32))
        );
        assert_eq!(
            get(&p, "AVEncCommonMaxBitRate"),
            Some(VARIANT::from(30_000_000u32))
        );
        assert_eq!(get(&p, "AVEncMPVGOPSize"), Some(VARIANT::from(60u32)));
        assert_eq!(
            get(&p, "AVEncMPVDefaultBPictureCount"),
            Some(VARIANT::from(0u32))
        );
        assert_eq!(get(&p, "AVLowLatencyMode"), Some(VARIANT::from(true)));
        assert_eq!(
            get(&p, "AVEncCommonQualityVsSpeed"),
            Some(VARIANT::from(67u32))
        );
        cfg.rate_control = RateControl::Cbr;
        let p = codec_props(&cfg);
        assert_eq!(
            get(&p, "AVEncCommonRateControlMode"),
            Some(VARIANT::from(0u32))
        );
        assert_eq!(get(&p, "AVEncCommonMaxBitRate"), None);
    }
}
