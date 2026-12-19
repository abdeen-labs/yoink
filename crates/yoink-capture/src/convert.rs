// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! GPU conversion of a captured frame into an NV12 slot (architecture 7.3).
//!
//! SDR: one `VideoProcessorBlt` (color conversion, scaling, letterbox). HDR: a pixel-shader pass
//! (tonemap and scale in linear light into an output-sized BGRA8 target), then a 1:1 blt to NV12.
//! Every D3D object is created once and cached; the per-frame work is state setting and draws.

use std::mem::ManuallyDrop;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BUFFER_DESC, D3D11_COMPARISON_NEVER, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_SAMPLER_DESC,
    D3D11_SUBRESOURCE_DATA, D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV, D3D11_TEXTURE_ADDRESS_CLAMP,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIDEO_COLOR, D3D11_VIDEO_COLOR_0,
    D3D11_VIDEO_COLOR_YCbCrA, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_STREAM,
    D3D11_VIDEO_USAGE_OPTIMAL_SPEED, D3D11_VIEWPORT, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2D, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext,
    ID3D11Multithread, ID3D11PixelShader, ID3D11RenderTargetView, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader, ID3D11VideoContext1,
    ID3D11VideoDevice, ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator,
    ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_RATIONAL,
    DXGI_SAMPLE_DESC,
};
use windows::core::{Interface, PCSTR, s};

use crate::error::{CaptureError, Ctx};
use crate::geometry::{Rect, dest_rect};
use crate::slots::SLOT_COUNT;
use crate::tonemap::{HLSL, TonemapParams};

/// Entries in a per-source-texture view cache. The WGC pool rotates through two buffers; a
/// little headroom covers a pool recreated in the same generation window.
const VIEW_CACHE: usize = 4;

/// Views keyed by the texture they were created for. The texture is held so its address cannot be
/// reused by another texture while the entry lives. All entries are dropped when the pool
/// generation changes.
struct ViewCache<V> {
    entries: [Option<(ID3D11Texture2D, V)>; VIEW_CACHE],
    next: usize,
    generation: u64,
}

impl<V> ViewCache<V> {
    fn new() -> Self {
        Self {
            entries: [const { None }; VIEW_CACHE],
            next: 0,
            generation: 0,
        }
    }

    fn get_or_create(
        &mut self,
        tex: &ID3D11Texture2D,
        generation: u64,
        create: impl FnOnce(&ID3D11Texture2D) -> Result<V, CaptureError>,
    ) -> Result<&V, CaptureError> {
        if generation != self.generation {
            self.entries = [const { None }; VIEW_CACHE];
            self.next = 0;
            self.generation = generation;
        }
        let raw = tex.as_raw();
        let idx = match self
            .entries
            .iter()
            .position(|e| e.as_ref().is_some_and(|(t, _)| t.as_raw() == raw))
        {
            Some(i) => i,
            None => {
                let v = create(tex)?;
                let i = self.next;
                self.entries[i] = Some((tex.clone(), v));
                self.next = (self.next + 1) % VIEW_CACHE;
                i
            }
        };
        Ok(&self.entries[idx].as_ref().expect("filled").1)
    }
}

/// A video processor for one input size, with output views on every slot.
struct VpPipe {
    in_size: (u32, u32),
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    out_views: Vec<ID3D11VideoProcessorOutputView>,
    inputs: ViewCache<ID3D11VideoProcessorInputView>,
}

impl VpPipe {
    fn new(
        vdev: &ID3D11VideoDevice,
        vctx: &ID3D11VideoContext1,
        in_size: (u32, u32),
        out_size: (u32, u32),
        slots: &[ID3D11Texture2D],
    ) -> Result<Self, CaptureError> {
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: DXGI_RATIONAL {
                Numerator: 60,
                Denominator: 1,
            },
            InputWidth: in_size.0.max(1),
            InputHeight: in_size.1.max(1),
            OutputFrameRate: DXGI_RATIONAL {
                Numerator: 60,
                Denominator: 1,
            },
            OutputWidth: out_size.0,
            OutputHeight: out_size.1,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        // SAFETY: `content` is a valid descriptor that outlives the call.
        let enumerator = unsafe { vdev.CreateVideoProcessorEnumerator(&content) }
            .ctx("ID3D11VideoDevice::CreateVideoProcessorEnumerator")?;
        // SAFETY: `enumerator` is live.
        let input_ok = unsafe { enumerator.CheckVideoProcessorFormat(DXGI_FORMAT_B8G8R8A8_UNORM) }
            .ctx("CheckVideoProcessorFormat(BGRA)")?;
        // SAFETY: `enumerator` is live.
        let output_ok = unsafe { enumerator.CheckVideoProcessorFormat(DXGI_FORMAT_NV12) }
            .ctx("CheckVideoProcessorFormat(NV12)")?;
        // D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT = 1, _OUTPUT = 2.
        if input_ok & 1 == 0 {
            return Err(CaptureError::Unsupported(
                "the video processor cannot read BGRA8",
            ));
        }
        if output_ok & 2 == 0 {
            return Err(CaptureError::Unsupported(
                "the video processor cannot write NV12",
            ));
        }
        // SAFETY: `enumerator` is live; rate conversion index 0 always exists.
        let processor = unsafe { vdev.CreateVideoProcessor(&enumerator, 0) }
            .ctx("ID3D11VideoDevice::CreateVideoProcessor")?;

        // Black given directly in the output's YCbCr space, as 8-bit studio-range code values
        // normalized to [0, 1] (Y 16, Cb and Cr 128). An RGBA black is not reliably converted
        // with the studio-range offset: the NVIDIA driver wrote Y 0 for it.
        let black = D3D11_VIDEO_COLOR {
            Anonymous: D3D11_VIDEO_COLOR_0 {
                YCbCr: D3D11_VIDEO_COLOR_YCbCrA {
                    Y: 16.0 / 255.0,
                    Cb: 128.0 / 255.0,
                    Cr: 128.0 / 255.0,
                    A: 1.0,
                },
            },
        };
        // SAFETY: `processor` is live and was created on this video device; `black` outlives the
        // call. These are state setters with no failure path.
        unsafe {
            vctx.VideoProcessorSetStreamFrameFormat(
                &processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            vctx.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            vctx.VideoProcessorSetStreamColorSpace1(
                &processor,
                0,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            );
            vctx.VideoProcessorSetOutputColorSpace1(
                &processor,
                DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
            );
            vctx.VideoProcessorSetOutputBackgroundColor(&processor, true, &black);
            vctx.VideoProcessorSetOutputTargetRect(&processor, false, None);
        }

        let ovd = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
            },
        };
        let mut out_views = Vec::with_capacity(slots.len());
        for slot in slots {
            let mut v = None;
            // SAFETY: `slot` is a live NV12 render-target texture; `ovd` outlives the call; `v`
            // receives an owned view.
            unsafe { vdev.CreateVideoProcessorOutputView(slot, &enumerator, &ovd, Some(&mut v)) }
                .ctx("ID3D11VideoDevice::CreateVideoProcessorOutputView")?;
            out_views.push(v.ok_or(CaptureError::Unsupported("no output view"))?);
        }
        Ok(Self {
            in_size,
            enumerator,
            processor,
            out_views,
            inputs: ViewCache::new(),
        })
    }

    /// Blts `src` (its `src_size` top-left part) into slot `slot` at `dst`; the rest of the slot
    /// becomes black.
    #[allow(clippy::too_many_arguments)]
    fn blt(
        &mut self,
        vdev: &ID3D11VideoDevice,
        vctx: &ID3D11VideoContext1,
        src: &ID3D11Texture2D,
        generation: u64,
        src_size: (u32, u32),
        dst: Rect,
        slot: usize,
    ) -> Result<(), CaptureError> {
        let enumerator = &self.enumerator;
        let view = self.inputs.get_or_create(src, generation, |tex| {
            let ivd = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: 0,
                    },
                },
            };
            let mut v = None;
            // SAFETY: `tex` is a live texture of a supported input format; `ivd` outlives the
            // call; `v` receives an owned view.
            unsafe { vdev.CreateVideoProcessorInputView(tex, enumerator, &ivd, Some(&mut v)) }
                .ctx("ID3D11VideoDevice::CreateVideoProcessorInputView")?;
            v.ok_or(CaptureError::Unsupported("no input view"))
        })?;
        let src_rect = RECT {
            left: 0,
            top: 0,
            right: src_size.0 as i32,
            bottom: src_size.1 as i32,
        };
        let dst_rect = RECT {
            left: dst.x as i32,
            top: dst.y as i32,
            right: dst.right() as i32,
            bottom: dst.bottom() as i32,
        };
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(view.clone())),
            ..Default::default()
        };
        // SAFETY: the processor, views and rectangles are live for the duration of the calls;
        // `stream` holds one owned reference to the input view, released right after.
        let r = unsafe {
            vctx.VideoProcessorSetStreamSourceRect(&self.processor, 0, true, Some(&src_rect));
            vctx.VideoProcessorSetStreamDestRect(&self.processor, 0, true, Some(&dst_rect));
            let r = vctx.VideoProcessorBlt(
                &self.processor,
                &self.out_views[slot],
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            r
        };
        r.ctx("ID3D11VideoContext::VideoProcessorBlt")
    }
}

/// The HDR pass: shaders, sampler, constants, the BGRA8 intermediate and its processor.
struct HdrPass {
    size: (u32, u32),
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    cbuf: ID3D11Buffer,
    uploaded: Option<TonemapParams>,
    target: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    srvs: ViewCache<ID3D11ShaderResourceView>,
    vp: Option<VpPipe>,
}

impl HdrPass {
    fn new(device: &ID3D11Device, size: (u32, u32)) -> Result<Self, CaptureError> {
        let vs_blob = compile(s!("vs_main"), s!("vs_5_0"))?;
        let ps_blob = compile(s!("ps_main"), s!("ps_5_0"))?;
        let mut vs = None;
        let mut ps = None;
        // SAFETY: the blobs hold compiled bytecode and outlive the calls; the out-pointers receive
        // owned shaders.
        unsafe {
            device
                .CreateVertexShader(blob_bytes(&vs_blob), None, Some(&mut vs))
                .ctx("ID3D11Device::CreateVertexShader")?;
            device
                .CreatePixelShader(blob_bytes(&ps_blob), None, Some(&mut ps))
                .ctx("ID3D11Device::CreatePixelShader")?;
        }
        let sd = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            MipLODBias: 0.0,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            BorderColor: [0.0; 4],
            MinLOD: 0.0,
            MaxLOD: f32::MAX,
        };
        let mut sampler = None;
        // SAFETY: `sd` is valid and outlives the call.
        unsafe { device.CreateSamplerState(&sd, Some(&mut sampler)) }
            .ctx("ID3D11Device::CreateSamplerState")?;
        let bd = D3D11_BUFFER_DESC {
            ByteWidth: 16,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut cbuf = None;
        // SAFETY: `bd` is valid and outlives the call; no initial data.
        unsafe { device.CreateBuffer(&bd, None, Some(&mut cbuf)) }
            .ctx("ID3D11Device::CreateBuffer")?;
        let td = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut target = None;
        // SAFETY: `td` is valid and outlives the call; no initial data.
        unsafe { device.CreateTexture2D(&td, None, Some(&mut target)) }
            .ctx("ID3D11Device::CreateTexture2D(HDR intermediate)")?;
        let target = target.ok_or(CaptureError::Unsupported("no intermediate texture"))?;
        let mut rtv = None;
        // SAFETY: `target` is a live render-target texture; default view description.
        unsafe { device.CreateRenderTargetView(&target, None, Some(&mut rtv)) }
            .ctx("ID3D11Device::CreateRenderTargetView")?;
        Ok(Self {
            size,
            vs: vs.ok_or(CaptureError::Unsupported("no vertex shader"))?,
            ps: ps.ok_or(CaptureError::Unsupported("no pixel shader"))?,
            sampler: sampler.ok_or(CaptureError::Unsupported("no sampler"))?,
            cbuf: cbuf.ok_or(CaptureError::Unsupported("no constant buffer"))?,
            uploaded: None,
            target,
            rtv: rtv.ok_or(CaptureError::Unsupported("no render target view"))?,
            srvs: ViewCache::new(),
            vp: None,
        })
    }

    /// Renders `src` (FP16 scRGB) tonemapped into the intermediate at `dst`, black elsewhere.
    fn draw(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        src: &ID3D11Texture2D,
        generation: u64,
        dst: Rect,
        params: TonemapParams,
    ) -> Result<(), CaptureError> {
        let srv = self
            .srvs
            .get_or_create(src, generation, |tex| {
                let mut v = None;
                // SAFETY: `tex` is a live FP16 texture with shader-resource binding (WGC
                // surfaces are created bindable); default view description.
                unsafe { device.CreateShaderResourceView(tex, None, Some(&mut v)) }
                    .ctx("ID3D11Device::CreateShaderResourceView")?;
                v.ok_or(CaptureError::Unsupported("no shader resource view"))
            })?
            .clone();
        if self.uploaded != Some(params) {
            let c = params.shader_constants();
            // SAFETY: `cbuf` is a 16-byte default-usage constant buffer; `c` is 16 bytes and
            // outlives the call.
            unsafe { ctx.UpdateSubresource(&self.cbuf, 0, None, c.as_ptr().cast(), 0, 0) };
            self.uploaded = Some(params);
        }
        let vp = D3D11_VIEWPORT {
            TopLeftX: dst.x as f32,
            TopLeftY: dst.y as f32,
            Width: dst.w as f32,
            Height: dst.h as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let full_cover = dst.x == 0 && dst.y == 0 && dst.w == self.size.0 && dst.h == self.size.1;
        // SAFETY: every bound object is live and belongs to this device; the arrays passed are
        // stack-local and outlive the calls. Bindings are cleared afterwards so the intermediate
        // can be read by the video processor and the source returned to WGC.
        unsafe {
            if !full_cover {
                ctx.ClearRenderTargetView(&self.rtv, &[0.0, 0.0, 0.0, 1.0]);
            }
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.PSSetShaderResources(0, Some(&[Some(srv)]));
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cbuf.clone())]));
            ctx.RSSetState(None);
            ctx.RSSetViewports(Some(&[vp]));
            ctx.OMSetBlendState(None, None, 0xffff_ffff);
            ctx.OMSetRenderTargets(Some(&[Some(self.rtv.clone())]), None);
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
            ctx.PSSetShaderResources(0, Some(&[None]));
        }
        Ok(())
    }
}

fn compile(entry: PCSTR, target: PCSTR) -> Result<ID3DBlob, CaptureError> {
    let mut code = None;
    let mut errors = None;
    // SAFETY: the source pointer and length describe `HLSL`, which is 'static; the name, entry and
    // target are NUL-terminated literals; the out-pointers receive owned blobs.
    let r = unsafe {
        D3DCompile(
            HLSL.as_ptr().cast(),
            HLSL.len(),
            s!("tonemap.hlsl"),
            None,
            None,
            entry,
            target,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = r {
        if let Some(err) = errors {
            let msg = String::from_utf8_lossy(blob_bytes(&err)).into_owned();
            log::error!("D3DCompile: {msg}");
        }
        return Err(CaptureError::from_windows("D3DCompile", e));
    }
    code.ok_or(CaptureError::Unsupported("D3DCompile returned no code"))
}

fn blob_bytes(b: &ID3DBlob) -> &[u8] {
    // SAFETY: a blob's pointer and size describe its live buffer, which lives as long as `b`.
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize()) }
}

/// Enters the device's multithread lock for a sequence of context calls, so another thread using
/// the same immediate context (the encoder) cannot interleave state changes.
struct MtLock<'a>(&'a ID3D11Multithread);

impl<'a> MtLock<'a> {
    fn new(mt: &'a ID3D11Multithread) -> Self {
        // SAFETY: `mt` is live; balanced by `Leave` in Drop.
        unsafe { mt.Enter() };
        Self(mt)
    }
}

impl Drop for MtLock<'_> {
    fn drop(&mut self) {
        // SAFETY: balances the `Enter` in `new` on the same thread.
        unsafe { self.0.Leave() };
    }
}

/// Creates the NV12 slot textures, all black (Y 16, U and V 128).
pub(crate) fn create_slots(
    device: &ID3D11Device,
    size: (u32, u32),
) -> Result<Vec<ID3D11Texture2D>, CaptureError> {
    let desc = nv12_desc(size);
    let (w, h) = (size.0 as usize, size.1 as usize);
    // One-time start-up allocation: the initial contents of a black NV12 picture.
    let mut black = vec![128u8; w * h * 3 / 2];
    black[..w * h].fill(16);
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: black.as_ptr().cast(),
        SysMemPitch: size.0,
        SysMemSlicePitch: 0,
    };
    let mut slots = Vec::with_capacity(SLOT_COUNT);
    for _ in 0..SLOT_COUNT {
        let mut t = None;
        // SAFETY: `desc` and `init` are valid; `black` holds the luma plane followed by the
        // interleaved chroma plane with pitch `size.0`, as D3D11 expects for NV12 initial data.
        unsafe { device.CreateTexture2D(&desc, Some(&init), Some(&mut t)) }
            .ctx("ID3D11Device::CreateTexture2D(NV12 slot)")?;
        slots.push(t.ok_or(CaptureError::Unsupported("no NV12 texture"))?);
    }
    Ok(slots)
}

/// The NV12 slot description shared with the encoder (brief: exactly these fields).
pub fn nv12_desc(size: (u32, u32)) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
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

pub(crate) struct Converter {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    mt: ID3D11Multithread,
    vdev: ID3D11VideoDevice,
    vctx: ID3D11VideoContext1,
    out: (u32, u32),
    pub(crate) slots: Vec<ID3D11Texture2D>,
    sdr: Option<VpPipe>,
    hdr: Option<HdrPass>,
}

impl Converter {
    pub(crate) fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        out: (u32, u32),
    ) -> Result<Self, CaptureError> {
        let mt: ID3D11Multithread = device.cast().ctx("ID3D11Device as ID3D11Multithread")?;
        let vdev: ID3D11VideoDevice = device
            .cast()
            .map_err(|_| CaptureError::Unsupported("the D3D11 device has no video support"))?;
        let vctx: ID3D11VideoContext1 = context.cast().map_err(|_| {
            CaptureError::Unsupported("the D3D11 context has no ID3D11VideoContext1")
        })?;
        let slots = create_slots(device, out)?;
        Ok(Self {
            device: device.clone(),
            context: context.clone(),
            mt,
            vdev,
            vctx,
            out,
            slots,
            sdr: None,
            hdr: None,
        })
    }

    /// Builds the SDR processor for `in_size` now, so start-up fails early if the hardware
    /// cannot do it.
    pub(crate) fn prepare_sdr(&mut self, in_size: (u32, u32)) -> Result<(), CaptureError> {
        if self.sdr.as_ref().is_none_or(|p| p.in_size != in_size) {
            self.sdr = None;
            self.sdr = Some(VpPipe::new(
                &self.vdev,
                &self.vctx,
                in_size,
                self.out,
                &self.slots,
            )?);
        }
        Ok(())
    }

    /// Builds the HDR pass now (shader compilation), so the first HDR frame is not delayed.
    pub(crate) fn prepare_hdr(&mut self) -> Result<(), CaptureError> {
        if self.hdr.is_none() {
            let mut pass = HdrPass::new(&self.device, self.out)?;
            pass.vp = Some(VpPipe::new(
                &self.vdev,
                &self.vctx,
                self.out,
                self.out,
                &self.slots,
            )?);
            self.hdr = Some(pass);
        }
        Ok(())
    }

    /// Converts `src` (`src_size` valid pixels, BGRA8 or FP16) into slot `slot`, letterboxed.
    pub(crate) fn convert(
        &mut self,
        src: &ID3D11Texture2D,
        src_format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
        generation: u64,
        src_size: (u32, u32),
        slot: usize,
        params: TonemapParams,
    ) -> Result<(), CaptureError> {
        let dst = dest_rect(src_size, self.out);
        let mt = self.mt.clone();
        let _lock = MtLock::new(&mt);
        if src_format == DXGI_FORMAT_R16G16B16A16_FLOAT {
            self.prepare_hdr()?;
            let pass = self.hdr.as_mut().expect("prepared");
            pass.draw(&self.device, &self.context, src, generation, dst, params)?;
            let full = Rect {
                x: 0,
                y: 0,
                w: self.out.0,
                h: self.out.1,
            };
            let target = pass.target.clone();
            pass.vp
                .as_mut()
                .expect("prepared")
                .blt(&self.vdev, &self.vctx, &target, 0, self.out, full, slot)
        } else {
            self.prepare_sdr(src_size)?;
            self.sdr
                .as_mut()
                .expect("prepared")
                .blt(&self.vdev, &self.vctx, src, generation, src_size, dst, slot)
        }
    }

    /// Test hook: runs the HDR pixel shader over `src` into the intermediate (which must be the
    /// same size for a 1:1 comparison) and returns the intermediate.
    #[cfg(test)]
    pub(crate) fn tonemap_only(
        &mut self,
        src: &ID3D11Texture2D,
        params: TonemapParams,
    ) -> Result<ID3D11Texture2D, CaptureError> {
        self.prepare_hdr()?;
        let full = Rect {
            x: 0,
            y: 0,
            w: self.out.0,
            h: self.out.1,
        };
        let _lock = MtLock::new(&self.mt);
        let pass = self.hdr.as_mut().expect("prepared");
        pass.draw(&self.device, &self.context, src, 1, full, params)?;
        Ok(pass.target.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tonemap::srgb_eotf;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_USAGE_STAGING,
    };
    use yoink_win::GpuDevice;

    /// f32 to IEEE half, round to nearest even (normal range and zero only; enough for tests).
    fn f16_bits(v: f32) -> u16 {
        if v == 0.0 {
            return 0;
        }
        let b = v.to_bits();
        let sign = ((b >> 16) & 0x8000) as u16;
        let exp = ((b >> 23) & 0xff) as i32 - 127 + 15;
        let mant = b & 0x7f_ffff;
        assert!((1..31).contains(&exp), "out of half range: {v}");
        let mut h = ((exp as u32) << 10) | (mant >> 13);
        let rest = mant & 0x1fff;
        if rest > 0x1000 || (rest == 0x1000 && (h & 1) == 1) {
            h += 1;
        }
        sign | h as u16
    }

    fn f16_to_f32(h: u16) -> f32 {
        let exp = ((h >> 10) & 0x1f) as i32;
        let mant = (h & 0x3ff) as f32;
        let s = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
        if exp == 0 {
            return s * mant * 2f32.powi(-24);
        }
        s * (1.0 + mant / 1024.0) * 2f32.powi(exp - 15)
    }

    #[test]
    fn half_conversion() {
        for v in [0.0f32, 1.0, 0.5, 2.5390625, 12.5, 100.0, 0.001] {
            let back = f16_to_f32(f16_bits(v));
            assert!((back - v).abs() <= v * 1e-3, "{v} -> {back}");
        }
        assert_eq!(f16_bits(1.0), 0x3c00);
        assert_eq!(f16_bits(-2.0), 0xc000);
    }

    #[test]
    #[ignore = "hardware"]
    fn hw_tonemap_shader_matches_cpu_reference() {
        let gpu = GpuDevice::for_monitor(None).expect("device");
        const W: u32 = 64;
        const H: u32 = 2;
        // Two rows: a gray ramp and a colored ramp, in scRGB (1.0 = 80 nits), from 0 to past
        // the peak of the most demanding parameter set.
        let mut texels = vec![[0.0f32; 4]; (W * H) as usize];
        for x in 0..W {
            let v = 16.0 * (x as f32 / (W - 1) as f32).powi(2); // 0..16 = 0..1280 nits
            texels[x as usize] = [v, v, v, 1.0];
            texels[(W + x) as usize] = [v, v * 0.5, v * 0.1, 1.0];
        }
        // What the GPU will actually read: values rounded to half precision.
        for t in &mut texels {
            for c in t.iter_mut() {
                *c = f16_to_f32(f16_bits(*c));
            }
        }
        let data: Vec<u16> = texels.iter().flatten().map(|&v| f16_bits(v)).collect();
        let desc = D3D11_TEXTURE2D_DESC {
            Width: W,
            Height: H,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: data.as_ptr().cast(),
            SysMemPitch: W * 8,
            SysMemSlicePitch: 0,
        };
        let mut src = None;
        // SAFETY: valid descriptor and initial data that outlive the call.
        unsafe {
            gpu.device
                .CreateTexture2D(&desc, Some(&init), Some(&mut src))
        }
        .unwrap();
        let src = src.unwrap();

        let mut conv = Converter::new(&gpu.device, &gpu.context, (W, H)).expect("converter");
        let mut worst = 0i32;
        for params in [
            TonemapParams::new(203.0, 1000.0),
            TonemapParams::new(80.0, 400.0),
            TonemapParams::new(300.0, 600.0),
        ] {
            let target = conv.tonemap_only(&src, params).expect("tonemap");
            let px = read_bgra(&gpu, &target, W, H);
            for (i, t) in texels.iter().enumerate() {
                let want = params
                    .apply([t[0], t[1], t[2]])
                    .map(|v| (v * 255.0).round() as i32);
                let got = px[i];
                // BGRA order in memory.
                let got = [got[2] as i32, got[1] as i32, got[0] as i32];
                for c in 0..3 {
                    let d = (got[c] - want[c]).abs();
                    worst = worst.max(d);
                    assert!(
                        d <= 2,
                        "{params:?} texel {i} in {:?}: gpu {got:?} cpu {want:?}",
                        &t[..3]
                    );
                }
            }
            // The fixed points survive the GPU path.
            assert_eq!(px[0][..3], [0, 0, 0]);
            assert_eq!(px[(W - 1) as usize][..3], [255, 255, 255]);
        }
        // Sanity of the helper used by color checks.
        assert!((srgb_eotf(0.5) - 0.214).abs() < 0.001);
        println!("tonemap shader vs CPU reference: worst difference {worst} code values");
    }

    fn read_bgra(gpu: &GpuDevice, tex: &ID3D11Texture2D, w: u32, h: u32) -> Vec<[u8; 4]> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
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
        // SAFETY: valid descriptor; no initial data.
        unsafe { gpu.device.CreateTexture2D(&desc, None, Some(&mut st)) }.unwrap();
        let st = st.unwrap();
        let mut out = Vec::new();
        // SAFETY: same-sized, same-format textures; the mapping is read within its row pitch and
        // height and unmapped before `st` is dropped.
        unsafe {
            gpu.context.CopyResource(&st, tex);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            gpu.context
                .Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m))
                .unwrap();
            for y in 0..h {
                let row = (m.pData as *const u8).add((y * m.RowPitch) as usize);
                for x in 0..w {
                    let p = row.add((x * 4) as usize);
                    out.push([*p, *p.add(1), *p.add(2), *p.add(3)]);
                }
            }
            gpu.context.Unmap(&st, 0);
        }
        out
    }
}
