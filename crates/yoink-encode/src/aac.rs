// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The Media Foundation AAC-LC encoder (synchronous MFT).

use windows::Win32::Media::MediaFoundation::{
    IMFMediaBuffer, IMFMediaType, IMFSample, IMFTransform, MF_E_NOTACCEPTING,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION,
    MF_MT_AAC_PAYLOAD_TYPE, MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE,
    MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_MT_USER_DATA, MFAudioFormat_AAC, MFAudioFormat_PCM,
    MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Audio,
    MFT_CATEGORY_AUDIO_ENCODER, MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT,
    MFT_FRIENDLY_NAME_Attribute, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_END_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER, MFT_REGISTER_TYPE_INFO,
};
use windows::core::GUID;
use yoink_media::{
    AAC_FRAME_SAMPLES, AUDIO_CHANNELS, AUDIO_SAMPLE_RATE, AudioParams, Hns, sample_pts,
};
use yoink_win::MfGuard;

use crate::error::{CandidateFailure, Ctx, EncodeError};
use crate::mf::{enum_activates, get_blob, get_string};

/// Encoder delay of the Media Foundation AAC encoder, in 48 kHz samples: a sample fed at input
/// index `i` comes out of a standard decoder at output index `i + AAC_ENCODER_DELAY`, where
/// output indices count from the first sample of encoder frame 0.
///
/// Measured on the dev machine (Windows 11 26300, "Microsoft AAC Audio Encoder MFT") by the
/// `hw_aac_delay` round-trip test: a single-sample click and a 1 ms tone burst, each at three
/// positions and all four bitrates, ADTS-wrapped and decoded with FFmpeg 9.1, reappear at
/// exactly the input index (delay 0 in all 24 cases). The encoder withholds its first two
/// frames' worth of output (the first frame comes out of the third 1024-frame `encode` call),
/// which absorbs its priming and the decoder's overlap, so frame 0 decodes to input samples
/// `0..1024`. `hw_aac_sine_all_bitrates` confirms the alignment over whole signals (about 65 dB
/// SNR against the input at this delay; one sample of misalignment would give under 20 dB).
pub const AAC_ENCODER_DELAY: i64 = 0;

/// AudioSpecificConfig for AAC-LC, 48 kHz, stereo: object type 2, frequency index 3, channel
/// configuration 2.
pub const AAC_LC_48K_STEREO_ASC: [u8; 2] = [0x11, 0x90];

/// Input frames per `ProcessInput` call (the input buffer holds this many).
const INPUT_CHUNK_FRAMES: usize = 4 * AAC_FRAME_SAMPLES as usize;
const BYTES_PER_FRAME: usize = 2 * AUDIO_CHANNELS as usize;
/// Size of `HEAACWAVEINFO` after `WAVEFORMATEX` in `MF_MT_USER_DATA`.
const HEAAC_INFO_LEN: usize = 12;

/// `MF_MT_AUDIO_AVG_BYTES_PER_SECOND` for the supported bitrates (96, 128, 160, 192 kbps).
pub fn aac_bytes_per_second(bitrate_kbps: u32) -> Option<u32> {
    match bitrate_kbps {
        96 | 128 | 160 | 192 => Some(bitrate_kbps * 1000 / 8),
        _ => None,
    }
}

/// pts of encoder output frame `j`, for a stream whose first input sample is at `t_first`.
pub fn aac_frame_pts(t_first: Hns, j: i64) -> Hns {
    t_first + sample_pts(j * AAC_FRAME_SAMPLES as i64 - AAC_ENCODER_DELAY)
}

/// The Media Foundation AAC-LC encoder: 48 kHz stereo 16-bit PCM in, raw AAC frames out.
pub struct AacEncoder {
    transform: IMFTransform,
    name: String,
    bitrate_kbps: u32,
    in_sample: IMFSample,
    in_buffer: IMFMediaBuffer,
    out_sample: IMFSample,
    out_buffer: IMFMediaBuffer,
    t_first: Option<Hns>,
    frames_in: i64,
    frames_out: i64,
    _mf: MfGuard,
}

// SAFETY: the Media Foundation AAC encoder and the samples/buffers it uses are free-threaded COM
// objects created in the MTA; the encoder is only used through `&mut self`.
unsafe impl Send for AacEncoder {}

fn audio_type(subtype: &GUID) -> Result<IMFMediaType, EncodeError> {
    // SAFETY: plain factory call.
    let t = unsafe { MFCreateMediaType() }.ctx("MFCreateMediaType")?;
    // SAFETY: `t` is live; keys and values are valid.
    unsafe {
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
            .ctx("SetGUID(MF_MT_MAJOR_TYPE)")?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype)
            .ctx("SetGUID(MF_MT_SUBTYPE)")?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
            .ctx("SetUINT32(MF_MT_AUDIO_BITS_PER_SAMPLE)")?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_SAMPLE_RATE)
            .ctx("SetUINT32(MF_MT_AUDIO_SAMPLES_PER_SECOND)")?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, AUDIO_CHANNELS as u32)
            .ctx("SetUINT32(MF_MT_AUDIO_NUM_CHANNELS)")?;
    }
    Ok(t)
}

fn new_sample(bytes: u32) -> Result<(IMFSample, IMFMediaBuffer), EncodeError> {
    // SAFETY: plain factory calls; the buffer is attached to the sample.
    let sample = unsafe { MFCreateSample() }.ctx("MFCreateSample")?;
    // SAFETY: as above.
    let buffer = unsafe { MFCreateMemoryBuffer(bytes) }.ctx("MFCreateMemoryBuffer")?;
    // SAFETY: both are live.
    unsafe { sample.AddBuffer(&buffer) }.ctx("IMFSample::AddBuffer")?;
    Ok((sample, buffer))
}

impl AacEncoder {
    /// Creates an encoder at `bitrate_kbps` (96, 128, 160 or 192). The calling thread must have
    /// COM initialised (MTA).
    pub fn new(bitrate_kbps: u32) -> Result<Self, EncodeError> {
        let bytes_per_sec = aac_bytes_per_second(bitrate_kbps).ok_or_else(|| {
            EncodeError::InvalidConfig(format!(
                "AAC bitrate {bitrate_kbps} kbps (expected 96, 128, 160 or 192)"
            ))
        })?;
        let mf = MfGuard::start()?;
        let activates = enum_activates(
            MFT_CATEGORY_AUDIO_ENCODER,
            MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
            MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Audio,
                guidSubtype: MFAudioFormat_AAC,
            },
        )?;
        let mut failures = Vec::new();
        for a in activates {
            let name = get_string(&a, &MFT_FRIENDLY_NAME_Attribute)
                .unwrap_or_else(|| "(unnamed AAC encoder)".into());
            // SAFETY: `a` is a live activation object from MFTEnumEx.
            let opened = unsafe { a.ActivateObject::<IMFTransform>() }
                .ctx("IMFActivate::ActivateObject")
                .and_then(|t| Self::configure(&t, bytes_per_sec).map(|()| t));
            match opened {
                Ok(transform) => {
                    let (in_sample, in_buffer) =
                        new_sample((INPUT_CHUNK_FRAMES * BYTES_PER_FRAME) as u32)?;
                    // SAFETY: the transform is live with both types set.
                    let osi = unsafe { transform.GetOutputStreamInfo(0) }
                        .ctx("IMFTransform::GetOutputStreamInfo")?;
                    let (out_sample, out_buffer) = new_sample(osi.cbSize.max(8192))?;
                    log::info!("AAC encoder: {name}, {bitrate_kbps} kbps");
                    return Ok(Self {
                        transform,
                        name,
                        bitrate_kbps,
                        in_sample,
                        in_buffer,
                        out_sample,
                        out_buffer,
                        t_first: None,
                        frames_in: 0,
                        frames_out: 0,
                        _mf: mf,
                    });
                }
                Err(e) => {
                    log::warn!("AAC encoder {name} failed to open: {e}");
                    failures.push(CandidateFailure {
                        name,
                        reason: e.to_string(),
                    });
                }
            }
        }
        Err(EncodeError::Message(format!(
            "no AAC encoder could be opened: {}",
            EncodeError::NoEncoder { failures }
        )))
    }

    fn configure(t: &IMFTransform, bytes_per_sec: u32) -> Result<(), EncodeError> {
        let input = audio_type(&MFAudioFormat_PCM)?;
        // SAFETY: `input` is live; keys and values are valid.
        unsafe {
            input
                .SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, BYTES_PER_FRAME as u32)
                .ctx("SetUINT32(MF_MT_AUDIO_BLOCK_ALIGNMENT)")?;
            input
                .SetUINT32(
                    &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                    AUDIO_SAMPLE_RATE * BYTES_PER_FRAME as u32,
                )
                .ctx("SetUINT32(MF_MT_AUDIO_AVG_BYTES_PER_SECOND)")?;
        }
        let output = audio_type(&MFAudioFormat_AAC)?;
        // SAFETY: `output` is live; keys and values are valid.
        unsafe {
            output
                .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_per_sec)
                .ctx("SetUINT32(MF_MT_AUDIO_AVG_BYTES_PER_SECOND)")?;
            output
                .SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)
                .ctx("SetUINT32(MF_MT_AAC_PAYLOAD_TYPE)")?;
            output
                .SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29)
                .ctx("SetUINT32(MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION)")?;
        }
        // SAFETY: `t` and the types are live.
        unsafe { t.SetInputType(0, &input, 0) }.ctx("IMFTransform::SetInputType")?;
        // SAFETY: as above.
        unsafe { t.SetOutputType(0, &output, 0) }.ctx("IMFTransform::SetOutputType")?;

        // SAFETY: the output type is set.
        if let Ok(cur) = unsafe { t.GetOutputCurrentType(0) }
            && let Some(ud) = get_blob(&cur, &MF_MT_USER_DATA)
        {
            match ud.get(HEAAC_INFO_LEN..) {
                Some(asc) if asc == AAC_LC_48K_STEREO_ASC => {
                    log::info!("AAC encoder AudioSpecificConfig {asc:02x?} matches");
                }
                Some(asc) => log::warn!(
                    "AAC encoder AudioSpecificConfig {asc:02x?} differs from {:02x?}",
                    AAC_LC_48K_STEREO_ASC
                ),
                None => log::warn!("AAC encoder MF_MT_USER_DATA too short ({} bytes)", ud.len()),
            }
        }
        // SAFETY: plain messages to a configured MFT.
        unsafe { t.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0) }
            .ctx("ProcessMessage(NOTIFY_BEGIN_STREAMING)")?;
        // SAFETY: as above.
        unsafe { t.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0) }
            .ctx("ProcessMessage(NOTIFY_START_OF_STREAM)")?;
        Ok(())
    }

    /// Stream parameters: 48 kHz, stereo, the bitrate, and the AudioSpecificConfig `11 90`.
    pub fn params(&self) -> AudioParams {
        AudioParams {
            sample_rate: AUDIO_SAMPLE_RATE,
            channels: AUDIO_CHANNELS,
            bitrate_bps: self.bitrate_kbps * 1000,
            asc: AAC_LC_48K_STEREO_ASC.to_vec(),
        }
    }

    /// Feed interleaved stereo i16 PCM whose first frame is at `pts`. Blocks must be contiguous;
    /// only the pts of the first block ever fed is used. `on_frame(pts, data)` is called once per
    /// finished raw AAC frame.
    pub fn encode(
        &mut self,
        pts: Hns,
        pcm: &[i16],
        on_frame: &mut dyn FnMut(Hns, &[u8]),
    ) -> Result<(), EncodeError> {
        if !pcm.len().is_multiple_of(AUDIO_CHANNELS as usize) {
            return Err(EncodeError::InvalidConfig(format!(
                "PCM block of {} values is not whole stereo frames",
                pcm.len()
            )));
        }
        let t_first = *self.t_first.get_or_insert(pts);
        for chunk in pcm.chunks(INPUT_CHUNK_FRAMES * AUDIO_CHANNELS as usize) {
            self.fill_input(t_first, chunk)?;
            loop {
                // SAFETY: the transform is live; `in_sample` holds `chunk`.
                match unsafe { self.transform.ProcessInput(0, &self.in_sample, 0) } {
                    Ok(()) => break,
                    Err(e) if e.code() == MF_E_NOTACCEPTING => {
                        if !self.drain_output(t_first, on_frame)? {
                            return Err(EncodeError::Message(
                                "AAC encoder refuses input but has no output".into(),
                            ));
                        }
                    }
                    Err(e) => return Err(EncodeError::win("IMFTransform::ProcessInput", e)),
                }
            }
            self.frames_in += (chunk.len() / AUDIO_CHANNELS as usize) as i64;
            self.drain_output(t_first, on_frame)?;
        }
        Ok(())
    }

    fn fill_input(&mut self, t_first: Hns, chunk: &[i16]) -> Result<(), EncodeError> {
        let bytes = std::mem::size_of_val(chunk);
        let mut ptr = std::ptr::null_mut();
        let mut max = 0u32;
        // SAFETY: `in_buffer` is live and not held by the MFT (all previous input was consumed
        // when the last drain reached NEED_MORE_INPUT). Unlocked below.
        unsafe { self.in_buffer.Lock(&mut ptr, Some(&mut max), None) }
            .ctx("IMFMediaBuffer::Lock")?;
        debug_assert!(bytes <= max as usize);
        // SAFETY: the locked buffer has `max >= bytes` writable bytes; `chunk` is `bytes` long;
        // they do not overlap.
        unsafe {
            std::ptr::copy_nonoverlapping(chunk.as_ptr().cast::<u8>(), ptr, bytes.min(max as usize))
        };
        // SAFETY: balances the Lock.
        unsafe { self.in_buffer.Unlock() }.ctx("IMFMediaBuffer::Unlock")?;
        // SAFETY: `in_buffer` and `in_sample` are live.
        unsafe {
            self.in_buffer
                .SetCurrentLength(bytes as u32)
                .ctx("IMFMediaBuffer::SetCurrentLength")?;
            self.in_sample
                .SetSampleTime(t_first + sample_pts(self.frames_in))
                .ctx("IMFSample::SetSampleTime")?;
            self.in_sample
                .SetSampleDuration(sample_pts((bytes / BYTES_PER_FRAME) as i64))
                .ctx("IMFSample::SetSampleDuration")?;
        }
        Ok(())
    }

    /// Calls `ProcessOutput` until the encoder needs more input. Returns whether any frame
    /// came out.
    fn drain_output(
        &mut self,
        t_first: Hns,
        on_frame: &mut dyn FnMut(Hns, &[u8]),
    ) -> Result<bool, EncodeError> {
        let mut any = false;
        loop {
            // SAFETY: `out_buffer` is live.
            unsafe { self.out_buffer.SetCurrentLength(0) }
                .ctx("IMFMediaBuffer::SetCurrentLength")?;
            let mut buf = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: std::mem::ManuallyDrop::new(Some(self.out_sample.clone())),
                dwStatus: 0,
                pEvents: std::mem::ManuallyDrop::new(None),
            }];
            let mut status = 0u32;
            // SAFETY: `buf` is a valid one-element array; the sample and any event collection
            // are taken back below.
            let r = unsafe { self.transform.ProcessOutput(0, &mut buf, &mut status) };
            let [b] = buf;
            drop(std::mem::ManuallyDrop::into_inner(b.pSample));
            drop(std::mem::ManuallyDrop::into_inner(b.pEvents));
            match r {
                Ok(()) => {}
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(any),
                Err(e) => return Err(EncodeError::win("IMFTransform::ProcessOutput", e)),
            }
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            // SAFETY: `out_buffer` is live; unlocked below.
            unsafe { self.out_buffer.Lock(&mut ptr, None, Some(&mut len)) }
                .ctx("IMFMediaBuffer::Lock")?;
            if len > 0 && !ptr.is_null() {
                // SAFETY: while locked, `ptr` points to `len` readable bytes.
                let data = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
                on_frame(aac_frame_pts(t_first, self.frames_out), data);
                self.frames_out += 1;
                any = true;
            }
            // SAFETY: balances the Lock.
            unsafe { self.out_buffer.Unlock() }.ctx("IMFMediaBuffer::Unlock")?;
        }
    }

    /// Frames delivered so far.
    pub fn frames_out(&self) -> i64 {
        self.frames_out
    }

    /// Friendly name of the MFT.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for AacEncoder {
    fn drop(&mut self) {
        // SAFETY: plain messages to a live MFT; errors are irrelevant at this point.
        unsafe {
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yoink_media::HNS_PER_SEC;

    #[test]
    fn bitrate_mapping() {
        assert_eq!(aac_bytes_per_second(96), Some(12_000));
        assert_eq!(aac_bytes_per_second(128), Some(16_000));
        assert_eq!(aac_bytes_per_second(160), Some(20_000));
        assert_eq!(aac_bytes_per_second(192), Some(24_000));
        assert_eq!(aac_bytes_per_second(64), None);
        assert_eq!(aac_bytes_per_second(0), None);
        assert_eq!(aac_bytes_per_second(320), None);
        assert!(matches!(
            AacEncoder::new(100),
            Err(EncodeError::InvalidConfig(_))
        ));
    }

    #[test]
    fn asc_bytes() {
        // 5 bits object type (2 = AAC LC), 4 bits frequency index (3 = 48 kHz), 4 bits channel
        // configuration (2), 3 bits zero.
        let v: u16 = (2 << 11) | (3 << 7) | (2 << 3);
        assert_eq!(v.to_be_bytes(), AAC_LC_48K_STEREO_ASC);
    }

    #[test]
    fn frame_pts_formula() {
        let t = 1_234_567;
        let d = AAC_ENCODER_DELAY;
        for j in [0i64, 1, 2, 3, 46, 47, 1000, 1_000_000] {
            let expected = t + ((j * 1024 - d) as i128 * HNS_PER_SEC as i128 / 48_000) as i64;
            assert_eq!(aac_frame_pts(t, j), expected, "frame {j}");
        }
        // 375 frames = 8 s exactly: no accumulated rounding, however far into the stream.
        for j in [375i64, 3_750_000] {
            assert_eq!(
                aac_frame_pts(0, j + 375) - aac_frame_pts(0, j),
                8 * HNS_PER_SEC
            );
        }
        // Consecutive frames are 1024 samples apart, within one 100 ns unit of rounding.
        for j in 1..1000i64 {
            let d = aac_frame_pts(0, j + 1) - aac_frame_pts(0, j);
            assert!((213_333..=213_334).contains(&d), "frame {j}: {d}");
        }
    }
}
