// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The `VideoEncoder` interface, encoder enumeration and selection.

use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, MFMediaType_Video, MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_ADAPTER_LUID,
    MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_HARDWARE_VENDOR_ID_Attribute,
    MFT_FRIENDLY_NAME_Attribute, MFT_REGISTER_TYPE_INFO, MFVideoFormat_H264,
};
use yoink_media::Hns;
use yoink_win::{GpuDevice, MfGuard};

use crate::error::{CandidateFailure, EncodeError};
use crate::mf::{enum_activates, get_string, vendor_name};

/// Rate-control mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateControl {
    /// Peak-constrained VBR, peak = 1.5 x mean.
    Vbr,
    /// Constant bitrate.
    Cbr,
}

/// Speed / quality trade-off (`AVEncCommonQualityVsSpeed` 33 / 50 / 67).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncoderPreset {
    /// Fastest.
    Performance,
    /// Middle.
    Balanced,
    /// Best quality.
    Quality,
}

impl EncoderPreset {
    /// The `AVEncCommonQualityVsSpeed` value.
    pub fn quality_vs_speed(self) -> u32 {
        match self {
            EncoderPreset::Performance => 33,
            EncoderPreset::Balanced => 50,
            EncoderPreset::Quality => 67,
        }
    }
}

/// Which hardware vendor's encoder to prefer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VendorPreference {
    /// The encoder on the capture adapter.
    Auto,
    /// NVIDIA (NVENC).
    Nvidia,
    /// AMD (AMF / VCN).
    Amd,
    /// Intel (Quick Sync).
    Intel,
}

impl VendorPreference {
    /// The vendor name as [`EncoderInfo::vendor`] spells it, `None` for `Auto`.
    pub fn vendor(self) -> Option<&'static str> {
        match self {
            VendorPreference::Auto => None,
            VendorPreference::Nvidia => Some("NVIDIA"),
            VendorPreference::Amd => Some("AMD"),
            VendorPreference::Intel => Some("Intel"),
        }
    }
}

/// What to encode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoEncoderConfig {
    /// Frame width (even).
    pub width: u32,
    /// Frame height (even).
    pub height: u32,
    /// Integer frame rate.
    pub fps: u32,
    /// Mean bitrate in bits per second.
    pub bitrate_bps: u32,
    /// Rate-control mode.
    pub rate_control: RateControl,
    /// Speed / quality preset.
    pub preset: EncoderPreset,
    /// Vendor preference.
    pub vendor: VendorPreference,
}

/// A hardware encoder as enumerated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncoderInfo {
    /// Friendly name of the MFT, e.g. "NVIDIA H.264 Encoder MFT".
    pub name: String,
    /// `NVIDIA`, `AMD`, `Intel`, or the raw vendor id string.
    pub vendor: String,
    /// Always true (there is no software fallback).
    pub hardware: bool,
}

/// One finished access unit.
#[derive(Clone, Copy, Debug)]
pub struct EncodedFrame<'a> {
    /// The `pts` passed to `try_submit` for this frame.
    pub pts: Hns,
    /// IDR access unit (decided by the bitstream).
    pub keyframe: bool,
    /// Annex B access unit; keyframes carry SPS and PPS before the IDR slice.
    pub data: &'a [u8],
}

/// Outcome of [`VideoEncoder::try_submit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitResult {
    /// The encoder took the frame and one reference to its token.
    Accepted,
    /// The encoder cannot take a frame now; no reference was taken.
    NotReady,
}

/// Counters of a video encoder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EncoderStats {
    /// Frames accepted.
    pub submitted: u64,
    /// Access units delivered.
    pub encoded: u64,
    /// Submits answered with `NotReady`.
    pub not_ready: u64,
    /// Average submit-to-output latency over the last second, in microseconds: from the `Accepted`
    /// submit to the `on_frame` call, so it includes the wait until the next `pump` (about one
    /// frame interval in the daemon's loop) on top of the encode time.
    pub latency_avg_us: u32,
    /// Maximum submit-to-output latency over the last second, in microseconds.
    pub latency_max_us: u32,
}

/// A hardware video encoder fed with NV12 D3D11 textures.
pub trait VideoEncoder: Send {
    /// What encoder this is.
    fn info(&self) -> &EncoderInfo;
    /// Offers one NV12 texture (on the device the encoder was created with) for encoding.
    /// Never blocks. `Accepted` takes one reference to `token`, returned later through
    /// `on_release` in [`pump`](Self::pump); `NotReady` takes none.
    fn try_submit(
        &mut self,
        texture: &ID3D11Texture2D,
        token: u32,
        pts: Hns,
    ) -> Result<SubmitResult, EncodeError>;
    /// Drain pending encoder events. Calls `on_frame` for every finished access unit and
    /// `on_release` with the token of every input texture the encoder no longer needs.
    fn pump(
        &mut self,
        on_frame: &mut dyn FnMut(EncodedFrame<'_>),
        on_release: &mut dyn FnMut(u32),
    ) -> Result<(), EncodeError>;
    /// Counters.
    fn stats(&self) -> EncoderStats;
}

/// One enumerated hardware H.264 MFT.
pub(crate) struct Candidate {
    pub activate: IMFActivate,
    pub info: EncoderInfo,
    pub luid: Option<i64>,
}

fn h264_output() -> MFT_REGISTER_TYPE_INFO {
    MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    }
}

/// Enumerates the hardware H.264 encoder MFTs. Needs Media Foundation started.
pub(crate) fn enumerate() -> Result<Vec<Candidate>, EncodeError> {
    let activates = enum_activates(
        MFT_CATEGORY_VIDEO_ENCODER,
        MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
        h264_output(),
    )?;
    Ok(activates
        .into_iter()
        .map(|activate| {
            let name = get_string(&activate, &MFT_FRIENDLY_NAME_Attribute)
                .unwrap_or_else(|| "(unnamed hardware H.264 encoder)".into());
            let vendor = get_string(&activate, &MFT_ENUM_HARDWARE_VENDOR_ID_Attribute)
                .map(|v| vendor_name(&v))
                .unwrap_or_default();
            // SAFETY: `activate` is a live activation object; the key is a valid GUID.
            let luid = unsafe { activate.GetUINT64(&MFT_ENUM_ADAPTER_LUID) }
                .ok()
                .map(|v| v as i64);
            Candidate {
                activate,
                info: EncoderInfo {
                    name,
                    vendor,
                    hardware: true,
                },
                luid,
            }
        })
        .collect())
}

/// The order in which to try candidates, as indices into `cands` (`(luid, vendor)` pairs).
///
/// `Auto`: encoders on `adapter_luid` first. A named vendor: that vendor's encoders first (those
/// on the adapter before others), then the remaining encoders on the adapter, then the rest.
/// Ties keep Media Foundation's order.
pub(crate) fn candidate_order(
    cands: &[(Option<i64>, &str)],
    adapter_luid: i64,
    pref: VendorPreference,
) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..cands.len()).collect();
    idx.sort_by_key(|&i| {
        let (luid, vendor) = cands[i];
        let off_adapter = luid != Some(adapter_luid);
        let other_vendor = pref.vendor().is_some_and(|v| v != vendor);
        (other_vendor, off_adapter)
    });
    idx
}

/// Lists the hardware H.264 encoders. Errors are logged and give an empty list.
pub fn list_video_encoders(gpu: &GpuDevice) -> Vec<EncoderInfo> {
    let _mf = match MfGuard::start() {
        Ok(g) => g,
        Err(e) => {
            log::error!("list_video_encoders: {e}");
            return Vec::new();
        }
    };
    match enumerate() {
        Ok(c) => {
            let order = candidate_order(
                &c.iter()
                    .map(|c| (c.luid, c.info.vendor.as_str()))
                    .collect::<Vec<_>>(),
                gpu.adapter_luid,
                VendorPreference::Auto,
            );
            order.into_iter().map(|i| c[i].info.clone()).collect()
        }
        Err(e) => {
            log::error!("list_video_encoders: {e}");
            Vec::new()
        }
    }
}

fn validate(cfg: &VideoEncoderConfig) -> Result<(), EncodeError> {
    if cfg.width == 0
        || cfg.height == 0
        || !cfg.width.is_multiple_of(2)
        || !cfg.height.is_multiple_of(2)
    {
        return Err(EncodeError::InvalidConfig(format!(
            "frame size {}x{} must be non-zero and even",
            cfg.width, cfg.height
        )));
    }
    if cfg.fps == 0 || cfg.fps > 1000 {
        return Err(EncodeError::InvalidConfig(format!(
            "frame rate {} out of range",
            cfg.fps
        )));
    }
    if cfg.bitrate_bps == 0 {
        return Err(EncodeError::InvalidConfig(
            "bitrate must be non-zero".into(),
        ));
    }
    Ok(())
}

/// Opens the best hardware H.264 encoder for `gpu` and `cfg` (see the module docs of
/// [`crate`]). The calling thread must have COM initialised (MTA).
pub fn create_video_encoder(
    gpu: &GpuDevice,
    cfg: &VideoEncoderConfig,
) -> Result<Box<dyn VideoEncoder>, EncodeError> {
    validate(cfg)?;
    let mf = MfGuard::start()?;
    let cands = enumerate()?;
    let order = candidate_order(
        &cands
            .iter()
            .map(|c| (c.luid, c.info.vendor.as_str()))
            .collect::<Vec<_>>(),
        gpu.adapter_luid,
        cfg.vendor,
    );
    let mut failures = Vec::new();
    let mut mf = Some(mf);
    for i in order {
        let c = &cands[i];
        let guard = mf.take().map_or_else(MfGuard::start, Ok)?;
        match crate::mf_video::MfH264Encoder::open(c, gpu, cfg, guard) {
            Ok(enc) => {
                log::info!(
                    "video encoder: {} ({}), {}x{} @ {} fps, {} bps {:?} {:?}",
                    c.info.name,
                    c.info.vendor,
                    cfg.width,
                    cfg.height,
                    cfg.fps,
                    cfg.bitrate_bps,
                    cfg.rate_control,
                    cfg.preset
                );
                return Ok(Box::new(enc));
            }
            Err(e) => {
                log::warn!("video encoder {} failed to open: {e}", c.info.name);
                failures.push(CandidateFailure {
                    name: c.info.name.clone(),
                    reason: e.to_string(),
                });
            }
        }
    }
    Err(EncodeError::NoEncoder { failures })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets() {
        assert_eq!(EncoderPreset::Performance.quality_vs_speed(), 33);
        assert_eq!(EncoderPreset::Balanced.quality_vs_speed(), 50);
        assert_eq!(EncoderPreset::Quality.quality_vs_speed(), 67);
    }

    #[test]
    fn ordering() {
        let c = [
            (Some(1), "Intel"),
            (Some(2), "NVIDIA"),
            (None, "AMD"),
            (Some(2), "AMD"),
        ];
        assert_eq!(
            candidate_order(&c, 2, VendorPreference::Auto),
            vec![1, 3, 0, 2]
        );
        assert_eq!(
            candidate_order(&c, 2, VendorPreference::Amd),
            vec![3, 2, 1, 0]
        );
        assert_eq!(
            candidate_order(&c, 2, VendorPreference::Intel),
            vec![0, 1, 3, 2]
        );
        assert_eq!(
            candidate_order(&c, 9, VendorPreference::Auto),
            vec![0, 1, 2, 3]
        );
        assert!(candidate_order(&[], 0, VendorPreference::Auto).is_empty());
    }

    #[test]
    fn config_validation() {
        let mut cfg = VideoEncoderConfig {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_bps: 20_000_000,
            rate_control: RateControl::Vbr,
            preset: EncoderPreset::Balanced,
            vendor: VendorPreference::Auto,
        };
        assert!(validate(&cfg).is_ok());
        cfg.width = 1921;
        assert!(validate(&cfg).is_err());
        cfg.width = 1920;
        cfg.fps = 0;
        assert!(validate(&cfg).is_err());
    }
}
