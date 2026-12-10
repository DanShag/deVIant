//! Host 2-pass TAAU + RCAS upscaler (opt-in alternative to the title's
//! 19-dispatch software FSR4 NewBE fallback).
//!
//! `VICTORY_HOST_UPSCALE`:
//! - unset / `0` / `off` / `false` / `no`: disabled (default); runs the title's original upscaler passes.
//! - `1` / `on` / `true` / `yes` / `taau`: enabled; runs the host 2-pass TAAU + RCAS upscaler.
//!
//! `VICTORY_HOST_UPSCALE_SHARP=<0..1>`: RCAS sharpening strength in Pass 2
//! (default `0.12`, `0` disables sharpening).

use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::s;

use crate::host::{HostList, host};

/// Title upscale dispatches replaced by the host upscaler.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Role {
    /// `6a6c7b7fde59134f`: reads render color/depth/MV + previous display history,
    /// writes resolved display image into intermediate `s0+24`.
    Prepass,
    /// The 17 internal CNN passes sharing the 21 MiB scratch buffer.
    Mid,
    /// `fdce2a0a9fb1521a`: copies unsharpened history to `s0+8` and writes
    /// RCAS-sharpened HDR output to `s0+16`.
    Postpass,
}

const PREPASS_HASH: &str = "6a6c7b7fde59134f";
const POSTPASS_HASH: &str = "fdce2a0a9fb1521a";
const MID_HASHES: [&str; 17] = [
    "f46117391dd81461",
    "8cbd7f5b9ce7530c",
    "85dea520c893a3d9",
    "32aa8384586e0f12",
    "f5ab5dcf95536794",
    "47d8c225abfcb246",
    "8fb5e4aa9c542c3f",
    "55c46e739fa0796a",
    "17af85f170e66f30",
    "80a0178d3a9d8d12",
    "477b52e73ddeb6f2",
    "8b437ab61d8008fe",
    "8e614708143ef917",
    "3d147e8190574516",
    "528278df1274cb33",
    "f7fc6c984427fef3",
    "c99e30956be0deaf",
];

/// Identifies a compute shader's role in the FSR4 NewBE upscale chain by its
/// 16-hex-char container hash.
pub(crate) fn role(hash: &str) -> Option<Role> {
    if hash == PREPASS_HASH {
        Some(Role::Prepass)
    } else if hash == POSTPASS_HASH {
        Some(Role::Postpass)
    } else if MID_HASHES.contains(&hash) {
        Some(Role::Mid)
    } else {
        None
    }
}

fn on_from(value: Option<&str>) -> bool {
    match value {
        Some(v) => matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "on" | "true" | "yes" | "taau"
        ),
        None => false,
    }
}

/// Whether the host upscaler is enabled (`VICTORY_HOST_UPSCALE`, default OFF).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| on_from(std::env::var("VICTORY_HOST_UPSCALE").ok().as_deref()))
}

fn sharpness() -> f32 {
    static SHARP: OnceLock<f32> = OnceLock::new();
    *SHARP.get_or_init(|| {
        std::env::var("VICTORY_HOST_UPSCALE_SHARP")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(0.12)
    })
}

/// Verified root/table dword coordinates in `6a6c7b7fde59134f` (Prepass).
pub(crate) const PREV_HISTORY: (u8, u32) = (1, 0);
pub(crate) const MOTION: (u8, u32) = (1, 8);
pub(crate) const DEPTH: (u8, u32) = (1, 16);
pub(crate) const COLOR: (u8, u32) = (1, 24);
pub(crate) const INTERMEDIATE: (u8, u32) = (0, 24);
pub(crate) const CBV_SLOT: usize = 3;

/// Verified table dword coordinates in `fdce2a0a9fb1521a` (Postpass).
pub(crate) const RESOLVED: (u8, u32) = (1, 72);
pub(crate) const HISTORY_OUT: (u8, u32) = (0, 8);
pub(crate) const COLOR_OUT: (u8, u32) = (0, 16);

const COMMON_HLSL: &str = r#"
static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);

float3 sanitize_rgb(float3 c) {
    c = (any(isnan(c)) || any(isinf(c))) ? 0.0 : c;
    return clamp(c, 0.0, 64000.0);
}

float3 tonemap(float3 c) {
    float l = dot(c, LUMA);
    return c / (1.0 + max(l, 0.0));
}

float3 untonemap(float3 c) {
    float l = dot(c, LUMA);
    return c / max(1.0 - l, 1e-4);
}

float3 rgb_to_ycocg(float3 c) {
    float y = 0.25 * c.r + 0.5 * c.g + 0.25 * c.b;
    float co = 0.5 * c.r - 0.5 * c.b;
    float cg = -0.25 * c.r + 0.5 * c.g - 0.25 * c.b;
    return float3(y, co, cg);
}

float3 ycocg_to_rgb(float3 ycc) {
    float y = ycc.x;
    float co = ycc.y;
    float cg = ycc.z;
    return float3(y + co - cg, y + cg, y - co - cg);
}

float3 clip_aabb(float3 aabb_min, float3 aabb_max, float3 center, float3 history) {
    float3 d = history - center;
    float3 t_exit = abs(d) > 1e-6
        ? max((aabb_min - center) / d, (aabb_max - center) / d)
        : float3(1.0, 1.0, 1.0);
    float t = min(1.0, min(t_exit.x, min(t_exit.y, t_exit.z)));
    return center + max(t, 0.0) * d;
}
"#;

const PREPASS_HLSL: &str = r#"
#define RS_PRE "CBV(b0), DescriptorTable(SRV(t0)), DescriptorTable(SRV(t1)), DescriptorTable(SRV(t2)), DescriptorTable(SRV(t3)), DescriptorTable(UAV(u0)), StaticSampler(s0, filter=FILTER_MIN_MAG_MIP_LINEAR, addressU=TEXTURE_ADDRESS_CLAMP, addressV=TEXTURE_ADDRESS_CLAMP, addressW=TEXTURE_ADDRESS_CLAMP)"
cbuffer Params : register(b0) {
    float4 c0;
    float4 c1;
    float4 c2;
    float4 c3;
    uint4 c4;
    uint4 c5;
};
Texture2D<float4> prev_history : register(t0);
Texture2D<float2> motion : register(t1);
Texture2D<float> depth_tex : register(t2);
Texture2D<float4> color_tex : register(t3);
RWTexture2D<float4> out_resolved : register(u0);
SamplerState lin : register(s0);

[RootSignature(RS_PRE)]
[numthreads(8, 8, 1)]
void taau_resolve(uint3 dtid : SV_DispatchThreadID) {
    uint disp_w = c4.x;
    uint disp_h = c4.y;
    uint reset_flag = c4.z;
    uint render_w = c4.w;
    uint render_h = c5.x;
    if (dtid.x >= disp_w || dtid.y >= disp_h || render_w == 0 || render_h == 0) return;

    float2 rx_unjit = c1.xy * float2(dtid.xy) + (0.5 * c1.xy - 0.5);
    float2 rx_jit = rx_unjit + c1.zw;
    int2 r_max = int2(int(render_w) - 1, int(render_h) - 1);
    int2 base = clamp(int2(round(rx_unjit)), int2(0, 0), r_max);

    float3 cur_sum = 0.0;
    float w_sum = 0.0;
    float3 m1 = 0.0;
    float3 m2 = 0.0;
    float3 cmin = 1e9;
    float3 cmax = -1e9;
    float best_d = -1.0;
    int2 best_coord = base;

    [unroll]
    for (int dy = -1; dy <= 1; dy++) {
        [unroll]
        for (int dx = -1; dx <= 1; dx++) {
            int2 tap = clamp(base + int2(dx, dy), int2(0, 0), r_max);
            float3 c = sanitize_rgb(color_tex.Load(int3(tap, 0)).rgb);
            float2 d = float2(tap) - rx_jit;
            float w = exp(-2.75 * dot(d, d));
            cur_sum += c * w;
            w_sum += w;

            float3 tm = rgb_to_ycocg(tonemap(c));
            m1 += tm;
            m2 += tm * tm;
            cmin = min(cmin, tm);
            cmax = max(cmax, tm);

            float dv = depth_tex.Load(int3(tap, 0));
            if (!(isnan(dv) || isinf(dv)) && dv > best_d) {
                best_d = dv;
                best_coord = tap;
            }
        }
    }

    float3 cur_rgb = w_sum > 1e-6
        ? sanitize_rgb(cur_sum / w_sum)
        : sanitize_rgb(color_tex.Load(int3(base, 0)).rgb);

    float2 mv = motion.Load(int3(best_coord, 0)).xy * c2.xy;
    if (any(isnan(mv)) || any(isinf(mv)) || max(abs(mv.x), abs(mv.y)) > 1e6) mv = 0.0;
    if (abs(mv.x) <= abs(c0.x) * 0.03125) mv.x = 0.0;
    if (abs(mv.y) <= abs(c0.y) * 0.03125) mv.y = 0.0;

    float2 disp_f = float2(disp_w, disp_h);
    float2 prev_px = float2(dtid.xy) + disp_f * mv;
    bool valid = (reset_flag == 0) && all(prev_px >= 0.0) && all(prev_px <= disp_f - 1.0);

    float3 cur_tm = tonemap(cur_rgb);
    float3 out_tm = cur_tm;

    if (valid) {
        float2 sample_pos = prev_px + 0.5;
        float2 tc = floor(sample_pos - 0.5) + 0.5;
        float2 f = sample_pos - tc;
        float2 f2 = f * f;
        float2 f3 = f2 * f;
        float2 w0 = f2 - 0.5 * (f3 + f);
        float2 w1 = 1.5 * f3 - 2.5 * f2 + 1.0;
        float2 w3 = 0.5 * (f3 - f2);
        float2 w2 = 1.0 - w0 - w1 - w3;
        float2 w12 = w1 + w2;
        float2 inv_disp = 1.0 / disp_f;
        float2 tc0 = (tc - 1.0) * inv_disp;
        float2 tc3 = (tc + 2.0) * inv_disp;
        float2 tc12 = (tc + w2 / max(w12, 1e-5)) * inv_disp;

        float wa = w12.x * w0.y;
        float wb = w0.x * w12.y;
        float wc = w12.x * w12.y;
        float wd = w3.x * w12.y;
        float we = w12.x * w3.y;
        float3 h = prev_history.SampleLevel(lin, float2(tc12.x, tc0.y), 0).rgb * wa
                 + prev_history.SampleLevel(lin, float2(tc0.x, tc12.y), 0).rgb * wb
                 + prev_history.SampleLevel(lin, float2(tc12.x, tc12.y), 0).rgb * wc
                 + prev_history.SampleLevel(lin, float2(tc3.x, tc12.y), 0).rgb * wd
                 + prev_history.SampleLevel(lin, float2(tc12.x, tc3.y), 0).rgb * we;
        float h_wsum = wa + wb + wc + wd + we;
        h = h_wsum > 1e-5
            ? h / h_wsum
            : prev_history.SampleLevel(lin, sample_pos * inv_disp, 0).rgb;
        h = sanitize_rgb(h);

        float speed = length(mv * disp_f);
        float gamma = lerp(1.15, 0.75, saturate(speed * 0.25));
        float3 mean = m1 / 9.0;
        float3 stddev = sqrt(max(m2 / 9.0 - mean * mean, 0.0));
        float3 bmin = max(cmin, mean - gamma * stddev);
        float3 bmax = min(cmax, mean + gamma * stddev);
        float3 cur_ycc = rgb_to_ycocg(cur_tm);
        float3 hist_ycc = rgb_to_ycocg(tonemap(h));
        float3 center_ycc = clamp(mean, bmin, bmax);
        float3 clipped_ycc = clip_aabb(bmin, bmax, center_ycc, hist_ycc);
        float3 hist_tm = max(ycocg_to_rgb(clipped_ycc), 0.0);

        float luma_diff = abs(cur_ycc.x - hist_ycc.x) / max(max(cur_ycc.x, hist_ycc.x), 0.05);
        float alpha = lerp(0.10, 0.42, saturate(max(speed * 0.22, luma_diff * 1.25)));
        out_tm = lerp(hist_tm, cur_tm, alpha);
    }

    float3 out_rgb = sanitize_rgb(untonemap(out_tm));
    out_resolved[dtid.xy] = float4(out_rgb, 1.0);
}
"#;

const POSTPASS_HLSL: &str = r#"
#define RS_POST "RootConstants(num32BitConstants=4, b0), DescriptorTable(SRV(t0)), DescriptorTable(UAV(u0)), DescriptorTable(UAV(u1))"
cbuffer FinishSet : register(b0) {
    uint disp_w;
    uint disp_h;
    float sharpness;
    uint _pad;
};
Texture2D<float4> resolved : register(t0);
RWTexture2D<float4> history_out : register(u0);
RWTexture2D<float4> color_out : register(u1);

[RootSignature(RS_POST)]
[numthreads(8, 8, 1)]
void taau_finish(uint3 dtid : SV_DispatchThreadID) {
    if (dtid.x >= disp_w || dtid.y >= disp_h) return;

    int2 max_c = int2(int(disp_w) - 1, int(disp_h) - 1);
    int2 p = int2(dtid.xy);
    float3 c = sanitize_rgb(resolved.Load(int3(p, 0)).rgb);
    history_out[dtid.xy] = float4(c, 1.0);

    float3 out_rgb = c;
    if (sharpness > 0.0) {
        float3 n = sanitize_rgb(resolved.Load(int3(clamp(p + int2(0, -1), int2(0, 0), max_c), 0)).rgb);
        float3 s = sanitize_rgb(resolved.Load(int3(clamp(p + int2(0, 1), int2(0, 0), max_c), 0)).rgb);
        float3 e = sanitize_rgb(resolved.Load(int3(clamp(p + int2(1, 0), int2(0, 0), max_c), 0)).rgb);
        float3 w = sanitize_rgb(resolved.Load(int3(clamp(p + int2(-1, 0), int2(0, 0), max_c), 0)).rgb);

        float3 tc = tonemap(c);
        float3 tn = tonemap(n);
        float3 ts = tonemap(s);
        float3 te = tonemap(e);
        float3 tw = tonemap(w);

        float3 mn = min(min(min(tn, ts), min(te, tw)), tc);
        float3 mx = max(max(max(tn, ts), max(te, tw)), tc);
        float hit_min = min(mn.r, min(mn.g, mn.b)) / max(4.0 * max(mx.r, max(mx.g, mx.b)), 1e-5);
        float hit_max = (1.0 - max(mx.r, max(mx.g, mx.b))) / max(4.0 - 4.0 * min(mn.r, min(mn.g, mn.b)), 1e-5);
        float lobe = max(-0.1875 * saturate(sharpness), -min(hit_min, hit_max));
        float3 sharp_tm = (tc + lobe * (tn + ts + te + tw)) / (1.0 + 4.0 * lobe);
        out_rgb = sanitize_rgb(untonemap(max(sharp_tm, 0.0)));
    }
    color_out[dtid.xy] = float4(out_rgb, 1.0);
}
"#;

struct Pass {
    pre_root: ID3D12RootSignature,
    pre_pso: ID3D12PipelineState,
    post_root: ID3D12RootSignature,
    post_pso: ID3D12PipelineState,
}
// SAFETY: D3D12 root signatures and pipeline states are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn make_stage(
    device: &ID3D12Device,
    hlsl: &str,
    entry: windows::core::PCSTR,
) -> windows::core::Result<(ID3D12RootSignature, ID3D12PipelineState)> {
    let source = format!("{COMMON_HLSL}\n{hlsl}");
    let code = crate::host::compile(&source, entry, s!("cs_5_1"))?;
    // SAFETY: the root signature is embedded in the compiled shader blob.
    unsafe {
        let root: ID3D12RootSignature = device.CreateRootSignature(0, &code)?;
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: code.as_ptr().cast(),
                BytecodeLength: code.len(),
            },
            ..Default::default()
        };
        let pso = device.CreateComputePipelineState(&desc)?;
        Ok((root, pso))
    }
}

fn make(device: &ID3D12Device) -> windows::core::Result<Pass> {
    let (pre_root, pre_pso) = make_stage(device, PREPASS_HLSL, s!("taau_resolve"))?;
    let (post_root, post_pso) = make_stage(device, POSTPASS_HLSL, s!("taau_finish"))?;
    Ok(Pass {
        pre_root,
        pre_pso,
        post_root,
        post_pso,
    })
}

fn pass() -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| {
        let host = host()?;
        make(&host.device)
            .inspect_err(|e| tracing::warn!(error = %e, "host upscaler failed to initialize"))
            .ok()
    })
    .as_ref()
}

fn uav_barrier(list: &ID3D12GraphicsCommandList) {
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                pResource: std::mem::ManuallyDrop::new(None),
            }),
        },
    };
    // SAFETY: an open command list.
    unsafe { list.ResourceBarrier(&[barrier]) };
}

pub(crate) struct PrepassViews {
    pub(crate) cbv: u64,
    pub(crate) prev_history: D3D12_GPU_DESCRIPTOR_HANDLE,
    pub(crate) motion: D3D12_GPU_DESCRIPTOR_HANDLE,
    pub(crate) depth: D3D12_GPU_DESCRIPTOR_HANDLE,
    pub(crate) color: D3D12_GPU_DESCRIPTOR_HANDLE,
    pub(crate) intermediate: D3D12_GPU_DESCRIPTOR_HANDLE,
    pub(crate) disp_size: [u32; 2],
}

pub(crate) struct PostpassViews {
    pub(crate) resolved: D3D12_GPU_DESCRIPTOR_HANDLE,
    pub(crate) history_out: D3D12_GPU_DESCRIPTOR_HANDLE,
    pub(crate) color_out: D3D12_GPU_DESCRIPTOR_HANDLE,
    pub(crate) disp_size: [u32; 2],
}

/// Runs Pass 1 (`taau_resolve`) in place of `6a6c7b7fde59134f`.
pub(crate) fn run_prepass(list: &HostList, views: &PrepassViews) -> bool {
    let Some(pass) = pass() else {
        return false;
    };
    static SAID: OnceLock<()> = OnceLock::new();
    SAID.get_or_init(|| {
        tracing::info!(
            disp = ?views.disp_size,
            sharp = sharpness(),
            "host TAAU upscaler active (VICTORY_HOST_UPSCALE=1)"
        );
    });
    let l = &list.list;
    // SAFETY: open command list with the shader-visible view heap already set,
    // and input/output textures already transitioned by the title's bind().
    unsafe {
        l.SetComputeRootSignature(&pass.pre_root);
        l.SetPipelineState(&pass.pre_pso);
        l.SetComputeRootConstantBufferView(0, views.cbv);
        l.SetComputeRootDescriptorTable(1, views.prev_history);
        l.SetComputeRootDescriptorTable(2, views.motion);
        l.SetComputeRootDescriptorTable(3, views.depth);
        l.SetComputeRootDescriptorTable(4, views.color);
        l.SetComputeRootDescriptorTable(5, views.intermediate);
        l.Dispatch(views.disp_size[0].div_ceil(8), views.disp_size[1].div_ceil(8), 1);
    }
    uav_barrier(l);
    true
}

/// Runs Pass 2 (`taau_finish`) in place of `fdce2a0a9fb1521a`.
pub(crate) fn run_postpass(list: &HostList, views: &PostpassViews) -> bool {
    let Some(pass) = pass() else {
        return false;
    };
    let words = [
        views.disp_size[0],
        views.disp_size[1],
        sharpness().to_bits(),
        0,
    ];
    let l = &list.list;
    // SAFETY: open command list with the shader-visible view heap already set,
    // and resolved/history/color textures already transitioned by bind().
    unsafe {
        l.SetComputeRootSignature(&pass.post_root);
        l.SetPipelineState(&pass.post_pso);
        l.SetComputeRoot32BitConstants(0, 4, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, views.resolved);
        l.SetComputeRootDescriptorTable(2, views.history_out);
        l.SetComputeRootDescriptorTable(3, views.color_out);
        l.Dispatch(views.disp_size[0].div_ceil(8), views.disp_size[1].div_ceil(8), 1);
    }
    uav_barrier(l);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_match_known_chain_hashes() {
        assert_eq!(role("6a6c7b7fde59134f"), Some(Role::Prepass));
        assert_eq!(role("fdce2a0a9fb1521a"), Some(Role::Postpass));
        for h in MID_HASHES {
            assert_eq!(role(h), Some(Role::Mid), "missing Mid hash {h}");
        }
        assert_eq!(role("0000000000000000"), None);
    }

    #[test]
    fn parse_switch_values() {
        assert!(!on_from(None));
        assert!(on_from(Some("1")));
        assert!(on_from(Some("on")));
        assert!(on_from(Some("true")));
        assert!(on_from(Some("yes")));
        assert!(on_from(Some("taau")));
        assert!(!on_from(Some("0")));
        assert!(!on_from(Some("OFF")));
        assert!(!on_from(Some("")));
    }

    #[test]
    fn the_passes_build() {
        let Some(host) = host() else {
            return;
        };
        make(&host.device).expect("upscale passes");
    }

    #[test]
    fn taau_and_finish_dispatch_on_host() {
        use windows::Win32::Graphics::Dxgi::Common::*;
        let Some(host) = host() else {
            return;
        };
        let pass = make(&host.device).expect("upscale passes");

        let tex2d = |w: u64, h: u32, fmt: DXGI_FORMAT, uav: bool| -> ID3D12Resource {
            let mut res = None;
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: w,
                Height: h,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: fmt,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: if uav {
                    D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS
                } else {
                    D3D12_RESOURCE_FLAG_NONE
                },
                ..Default::default()
            };
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES {
                            Type: D3D12_HEAP_TYPE_DEFAULT,
                            ..Default::default()
                        },
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_RESOURCE_STATE_COMMON,
                        None,
                        &mut res,
                    )
                    .unwrap();
            }
            res.unwrap()
        };

        let buf_upload = |bytes: &[u8]| -> ID3D12Resource {
            let mut res = None;
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: bytes.len().max(256) as u64,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_UNKNOWN,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES {
                            Type: D3D12_HEAP_TYPE_UPLOAD,
                            ..Default::default()
                        },
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_RESOURCE_STATE_GENERIC_READ,
                        None,
                        &mut res,
                    )
                    .unwrap();
                let r: ID3D12Resource = res.unwrap();
                let mut p = std::ptr::null_mut();
                r.Map(0, None, Some(&mut p)).unwrap();
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast(), bytes.len());
                r.Unmap(0, None);
                r
            }
        };

        let rw = 16u32;
        let rh = 16u32;
        let dw = 24u32;
        let dh = 24u32;

        let prev_hist = tex2d(u64::from(dw), dh, DXGI_FORMAT_R16G16B16A16_FLOAT, true);
        let motion = tex2d(u64::from(rw), rh, DXGI_FORMAT_R16G16_FLOAT, false);
        let depth = tex2d(u64::from(rw), rh, DXGI_FORMAT_R32_TYPELESS, false);
        let color = tex2d(u64::from(rw), rh, DXGI_FORMAT_R16G16B16A16_FLOAT, false);
        let inter = tex2d(u64::from(dw), dh, DXGI_FORMAT_R16G16B16A16_FLOAT, true);
        let hist_out = tex2d(u64::from(dw), dh, DXGI_FORMAT_R16G16B16A16_FLOAT, true);
        let color_out = tex2d(u64::from(dw), dh, DXGI_FORMAT_R16G16B16A16_FLOAT, true);

        // Half-float 1.0 = 0x3C00 (RGBA16F = 8 bytes/texel). Fill color with solid (1.0, 0.5, 0.25, 1.0).
        let f16_one = 0x3C00u16;
        let f16_half = 0x3800u16;
        let f16_qtr = 0x3400u16;
        let pitch = 256usize; // D3D12_TEXTURE_DATA_PITCH_ALIGNMENT
        let mut color_bytes = vec![0u8; pitch * rh as usize];
        for y in 0..rh as usize {
            for x in 0..rw as usize {
                let off = y * pitch + x * 8;
                color_bytes[off..off + 2].copy_from_slice(&f16_one.to_le_bytes());
                color_bytes[off + 2..off + 4].copy_from_slice(&f16_half.to_le_bytes());
                color_bytes[off + 4..off + 6].copy_from_slice(&f16_qtr.to_le_bytes());
                color_bytes[off + 6..off + 8].copy_from_slice(&f16_one.to_le_bytes());
            }
        }
        let color_up = buf_upload(&color_bytes);

        let mut cbv_bytes = vec![0u8; 256];
        let put_f = |buf: &mut [u8], idx: usize, v: f32| {
            buf[idx * 4..idx * 4 + 4].copy_from_slice(&v.to_bits().to_le_bytes());
        };
        let put_u = |buf: &mut [u8], idx: usize, v: u32| {
            buf[idx * 4..idx * 4 + 4].copy_from_slice(&v.to_le_bytes());
        };
        put_f(&mut cbv_bytes, 4, rw as f32 / dw as f32);
        put_f(&mut cbv_bytes, 5, rh as f32 / dh as f32);
        put_f(&mut cbv_bytes, 8, 1.0);
        put_f(&mut cbv_bytes, 9, 1.0);
        put_f(&mut cbv_bytes, 10, dw as f32);
        put_f(&mut cbv_bytes, 11, dh as f32);
        put_u(&mut cbv_bytes, 16, dw);
        put_u(&mut cbv_bytes, 17, dh);
        put_u(&mut cbv_bytes, 18, 1); // reset = 1
        put_u(&mut cbv_bytes, 19, rw);
        put_u(&mut cbv_bytes, 20, rh);
        let cbv_reset1 = buf_upload(&cbv_bytes);
        put_u(&mut cbv_bytes, 18, 0); // reset = 0
        let cbv_reset0 = buf_upload(&cbv_bytes);

        let heap: ID3D12DescriptorHeap = unsafe {
            host.device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 9,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    ..Default::default()
                })
                .unwrap()
        };
        let inc = unsafe {
            host.device
                .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
        } as usize;
        let cpu0 = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
        let gpu0 = unsafe { heap.GetGPUDescriptorHandleForHeapStart() };
        let cpu = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu0.ptr + i * inc };
        let gpu = |i: usize| D3D12_GPU_DESCRIPTOR_HANDLE { ptr: gpu0.ptr + (i * inc) as u64 };

        let srv_desc = |fmt: DXGI_FORMAT| D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: fmt,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() },
            },
        };
        let uav_desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_UAV::default(),
            },
        };
        unsafe {
            host.device.CreateShaderResourceView(&prev_hist, Some(&srv_desc(DXGI_FORMAT_R16G16B16A16_FLOAT)), cpu(0));
            host.device.CreateShaderResourceView(&motion, Some(&srv_desc(DXGI_FORMAT_R16G16_FLOAT)), cpu(1));
            host.device.CreateShaderResourceView(&depth, Some(&srv_desc(DXGI_FORMAT_R32_FLOAT)), cpu(2));
            host.device.CreateShaderResourceView(&color, Some(&srv_desc(DXGI_FORMAT_R16G16B16A16_FLOAT)), cpu(3));
            host.device.CreateUnorderedAccessView(&inter, None, Some(&uav_desc), cpu(4));
            host.device.CreateShaderResourceView(&inter, Some(&srv_desc(DXGI_FORMAT_R16G16B16A16_FLOAT)), cpu(5));
            host.device.CreateUnorderedAccessView(&hist_out, None, Some(&uav_desc), cpu(6));
            host.device.CreateUnorderedAccessView(&color_out, None, Some(&uav_desc), cpu(7));
            host.device.CreateShaderResourceView(&hist_out, Some(&srv_desc(DXGI_FORMAT_R16G16B16A16_FLOAT)), cpu(8));
        }

        let readback_buf: ID3D12Resource = {
            let mut res = None;
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: (pitch * dh as usize) as u64,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_UNKNOWN,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES {
                            Type: D3D12_HEAP_TYPE_READBACK,
                            ..Default::default()
                        },
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut res,
                    )
                    .unwrap();
            }
            res.unwrap()
        };

        let tr = |r: &ID3D12Resource, from, to| {
            crate::host::transition(r, from, to)
        };

        let list = host.new_list().unwrap();
        let l = &list.list;
        let run_pair = |prev_gpu: D3D12_GPU_DESCRIPTOR_HANDLE, cbv_va: u64| unsafe {
            l.SetComputeRootSignature(&pass.pre_root);
            l.SetPipelineState(&pass.pre_pso);
            l.SetComputeRootConstantBufferView(0, cbv_va);
            l.SetComputeRootDescriptorTable(1, prev_gpu);
            l.SetComputeRootDescriptorTable(2, gpu(1));
            l.SetComputeRootDescriptorTable(3, gpu(2));
            l.SetComputeRootDescriptorTable(4, gpu(3));
            l.SetComputeRootDescriptorTable(5, gpu(4));
            l.Dispatch(dw.div_ceil(8), dh.div_ceil(8), 1);
            uav_barrier(l);
            l.ResourceBarrier(&[tr(&inter, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE)]);
            let words = [dw, dh, 0.25f32.to_bits(), 0];
            l.SetComputeRootSignature(&pass.post_root);
            l.SetPipelineState(&pass.post_pso);
            l.SetComputeRoot32BitConstants(0, 4, words.as_ptr().cast(), 0);
            l.SetComputeRootDescriptorTable(1, gpu(5));
            l.SetComputeRootDescriptorTable(2, gpu(6));
            l.SetComputeRootDescriptorTable(3, gpu(7));
            l.Dispatch(dw.div_ceil(8), dh.div_ceil(8), 1);
            uav_barrier(l);
        };

        unsafe {
            l.ResourceBarrier(&[tr(&color, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST)]);
            let dst = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&color),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let src = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&color_up),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                            Width: rw,
                            Height: rh,
                            Depth: 1,
                            RowPitch: pitch as u32,
                        },
                    },
                },
            };
            l.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
            l.ResourceBarrier(&[
                tr(&color, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE),
                tr(&prev_hist, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE),
                tr(&motion, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE),
                tr(&depth, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE),
                tr(&inter, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
                tr(&hist_out, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
                tr(&color_out, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
            ]);
            l.SetDescriptorHeaps(&[Some(heap.clone())]);

            // Frame 1: reset=1
            run_pair(gpu(0), cbv_reset1.GetGPUVirtualAddress());
            // Frame 2: reset=0, reads hist_out as previous history
            l.ResourceBarrier(&[
                tr(&inter, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
                tr(&hist_out, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE),
            ]);
            l.SetComputeRootSignature(&pass.pre_root);
            l.SetPipelineState(&pass.pre_pso);
            l.SetComputeRootConstantBufferView(0, cbv_reset0.GetGPUVirtualAddress());
            l.SetComputeRootDescriptorTable(1, gpu(8));
            l.SetComputeRootDescriptorTable(2, gpu(1));
            l.SetComputeRootDescriptorTable(3, gpu(2));
            l.SetComputeRootDescriptorTable(4, gpu(3));
            l.SetComputeRootDescriptorTable(5, gpu(4));
            l.Dispatch(dw.div_ceil(8), dh.div_ceil(8), 1);
            uav_barrier(l);
            l.ResourceBarrier(&[
                tr(&inter, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE),
                tr(&hist_out, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
            ]);
            let words = [dw, dh, 0.25f32.to_bits(), 0];
            l.SetComputeRootSignature(&pass.post_root);
            l.SetPipelineState(&pass.post_pso);
            l.SetComputeRoot32BitConstants(0, 4, words.as_ptr().cast(), 0);
            l.SetComputeRootDescriptorTable(1, gpu(5));
            l.SetComputeRootDescriptorTable(2, gpu(6));
            l.SetComputeRootDescriptorTable(3, gpu(7));
            l.Dispatch(dw.div_ceil(8), dh.div_ceil(8), 1);
            uav_barrier(l);

            l.ResourceBarrier(&[tr(&color_out, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            let rb_dst = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&readback_buf),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                            Width: dw,
                            Height: dh,
                            Depth: 1,
                            RowPitch: pitch as u32,
                        },
                    },
                },
            };
            let rb_src = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&color_out),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            l.CopyTextureRegion(&rb_dst, 0, 0, 0, &rb_src, None);
        }
        list.close();
        host.execute(&[&list]);
        unsafe { host.device.GetDeviceRemovedReason().unwrap() };

        let mut ptr = std::ptr::null_mut();
        unsafe {
            readback_buf.Map(0, None, Some(&mut ptr)).unwrap();
            let center = std::slice::from_raw_parts(ptr.cast::<u8>().add(12 * pitch + 12 * 8), 8);
            let r = u16::from_le_bytes([center[0], center[1]]);
            let g = u16::from_le_bytes([center[2], center[3]]);
            let b = u16::from_le_bytes([center[4], center[5]]);
            let a = u16::from_le_bytes([center[6], center[7]]);
            readback_buf.Unmap(0, None);
            assert_eq!((r, g, b, a), (f16_one, f16_half, f16_qtr, f16_one));
        }
    }
}
