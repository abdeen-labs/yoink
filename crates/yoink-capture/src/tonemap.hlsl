// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// HDR pass of yoink-capture: renders an FP16 scRGB capture into an output-sized BGRA8 target.
// The viewport does the letterboxing; the linear sampler does the scaling in linear light.
// The maths mirror `TonemapParams::apply` in tonemap.rs (architecture 7.3).

Texture2D<float4> src : register(t0);
SamplerState linear_clamp : register(s0);

cbuffer Params : register(b0)
{
    float sdr_scale;   // 80 / W
    float inv_s_max;   // 1 / s_max, s_max = (P / W - k) / (1 - k)
    float2 unused;
};

struct VsOut
{
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
};

// Fullscreen triangle from the vertex id; no vertex or index buffer.
VsOut vs_main(uint id : SV_VertexID)
{
    VsOut o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.uv = uv;
    o.pos = float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    return o;
}

static const float KNEE = 0.75;

float3 srgb_oetf(float3 x)
{
    float3 lo = 12.92 * x;
    float3 hi = 1.055 * pow(max(x, 1e-8), 1.0 / 2.4) - 0.055;
    // Component-wise choice (fxc evaluates the vector ternary per component).
    return (x <= 0.0031308) ? lo : hi;
}

float4 ps_main(VsOut i) : SV_Target
{
    float3 x = max(src.Sample(linear_clamp, i.uv).rgb, 0.0) * sdr_scale;
    float m = max(x.r, max(x.g, x.b));
    if (m > KNEE)
    {
        float s = (m - KNEE) / (1.0 - KNEE);
        float m2 = KNEE + (1.0 - KNEE) * (s / (1.0 + s)) * (1.0 + inv_s_max);
        x *= m2 / m;
    }
    return float4(srgb_oetf(saturate(x)), 1.0);
}
