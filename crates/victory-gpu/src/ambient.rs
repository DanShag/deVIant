//! A stand-in for the indirect light the title traces rays for.
//!
//! With the ray-tracing structure builder off (`crate::pipeline::builder_runs`)
//! the title's rays find nothing. Its program that resolves the diffuse light
//! of its screen probes (`CS_ScreenProbes_TemporalResolve_*`) then leaves the
//! sky's light outdoors, nothing indoors (walls are black where no lamp or
//! sun reaches) and, in blocks of the picture's tiles, what the probes'
//! memory held. Right after that program the light is raised to an estimate
//! and bounded by a multiple of it.
//!
//! That a stand-in can be put there, and in which of the program's images,
//! is beloooo's find (VIctory-Belobug-AMD, 06031237, 4f45ab88, cd9f78ce,
//! GPL-3.0-or-later), which puts a constant there, shaded in creases from the
//! scene's depth. The estimate here is worked out from the frame instead, so
//! it follows the hour, the room and its lamps by itself: the light the
//! visible surfaces send out (the title keeps it for its own screen traces:
//! `CS_CacheScreenSpaceRadiance`, the frame before) is averaged in 64x36
//! cells, and every point gets the mean of the cells weighted by the share of
//! its surroundings they cover, as a directional value (first-order harmonics
//! at 160x90 points, taken between them by depth).
//!
//! What it assumes: what is not on screen sends out what is (with a slow
//! mean of the last seconds, so that turning into a dark corner is not black
//! at once). No occlusion but the creases'.
//!
//! `VICTORY_AMBIENT`:
//! - unset: `0.6` estimate when the BVH builder is off.
//! - `0`/`off`: the title's own output.
//! - a number: that share of the estimate (1: all of it).
//! - `constant:<level>`: the constant, as beloooo's fork has it.
//!
//! `VICTORY_AMBIENT_SHADE=<strength>,<radius in metres>` sets the creases.
//!
//! The air of a room is lit by the same probes: without rays they hold the
//! sky's light indoors too, a brown veil at sunset. `VICTORY_AMBIENT_AIR`
//! bounds what the air scatters by a multiple of the light around.
//!
//! `VICTORY_AMBIENT_REFLECTION` and `VICTORY_AMBIENT_PARTICLES` similarly bound
//! missed reflections / specular caustics and the `ptfx` sprite light atlas
//! by a multiple of the surrounding light (`0`: off).

use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::s;

use crate::host::{HostList, host};

/// Programs of the title the stand-in follows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Role {
    /// Resolves the diffuse light.
    Resolve,
    /// Keeps the light visible surfaces send out.
    Radiance,
    /// Adds the lamps' light to what the air scatters (the last program
    /// that writes that volume before it is summed up along the view).
    Air,
    /// Bounds missed screen-space reflections by the visible/room light so
    /// interiors are not flooded with outdoor sky cyan without BVH.
    Reflection,
    /// Bounds the particle light atlas (`ptfx_CS_lightAtlas*`) by the room's
    /// slow average light so indoor dust motes do not receive un-occluded sky.
    Particles,
    /// Reflections' ray-miss sky lookup (`CS_RayMiss_<8hex>_`), ported from
    /// CNF Larp / VIctory-Hydra (GPL-3.0-or-later).
    Miss,
}

/// The program's part in this, by its name in the container.
pub(crate) fn role(container: &[u8]) -> Option<Role> {
    let has = |name: &[u8]| container.windows(name.len()).any(|w| w == name);
    if has(b"CS_ScreenProbes_TemporalResolve") {
        Some(Role::Resolve)
    } else if has(b"CS_CacheScreenSpaceRadiance") {
        Some(Role::Radiance)
    } else if has(b"CS_AccumulateLocalLightInscatteringVolume") {
        Some(Role::Air)
    } else if has(b"CS_ResolveScreenSpace") {
        Some(Role::Reflection)
    } else if has(b"ptfx_CS_lightAtlas") {
        Some(Role::Particles)
    } else if is_miss(container) {
        Some(Role::Miss)
    } else {
        None
    }
}

/// `CS_RayMiss_` and the eight hex digits of a variant's hash (`CS_RayMiss_Volumetrics`
/// and screen-probe miss shaders do not match).
fn is_miss(container: &[u8]) -> bool {
    const NAME: &[u8] = b"CS_RayMiss_";
    container.windows(NAME.len() + 9).any(|w| {
        w.starts_with(NAME)
            && w[NAME.len()..NAME.len() + 8]
                .iter()
                .all(u8::is_ascii_hexdigit)
            && w[NAME.len() + 8] == b'_'
    })
}

/// Where the resolve writes the diffuse light (R9G9B9E5 as 32-bit integers)
/// and reads the scene's depth, and where the other writes the light of
/// visible surfaces: root parameter and place in its table, in dwords.
pub(crate) const LIGHT: (u8, u32) = (1, 176);
pub(crate) const SPECULAR_PACKED: (u8, u32) = (1, 152);
pub(crate) const SPECULAR: (u8, u32) = (1, 192);
pub(crate) const DEPTH: (u8, u32) = (0, 464);
pub(crate) const RADIANCE: (u8, u32) = (1, 16);
/// Where the light the air scatters is.
pub(crate) const AIR: (u8, u32) = (1, 32);
/// Where screen-space reflections are written (`CS_ResolveScreenSpace`).
pub(crate) const REFLECTION: (u8, u32) = (1, 128);
/// Where `CS_RayMiss` writes sky radiance for missed rays (half-res `R11G11B10_FLOAT`).
pub(crate) const MISS_LIGHT: (u8, u32) = (1, 104);
/// Where the particle light atlas is written (`ptfx_CS_lightAtlas*`, R9G9B9E5 as uint).
pub(crate) const PARTICLE_LIGHT: (u8, u32) = (1, 104);
/// The reflections' miss program's first root constant: which surfaces its rays are of.
pub(crate) const MISS_OPAQUE: u32 = 0;
pub(crate) const MISS_ALPHA: u32 = 1;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Set {
    Off,
    Estimate(f32),
    Constant(f32),
}

fn parse(set: &str) -> Set {
    let set = set.trim();
    let number = |t: &str| t.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0);
    match set.strip_prefix("constant:") {
        Some(level) => number(level).map_or(Set::Off, Set::Constant),
        None => number(set).map_or(Set::Off, Set::Estimate),
    }
}

fn set() -> Set {
    static SET: OnceLock<Set> = OnceLock::new();
    *SET.get_or_init(|| match std::env::var("VICTORY_AMBIENT") {
        Ok(v) => parse(&v),
        Err(_) => Set::Estimate(0.6),
    })
}

/// Whether the stand-in is on: set, and the title's rays find nothing.
pub(crate) fn on() -> bool {
    set() != Set::Off && !crate::pipeline::builder_runs()
}

/// The most the air scatters, as a multiple of the light around
/// (`VICTORY_AMBIENT_AIR=<multiple>`; unset or 0: what the title has).
fn air() -> f32 {
    static SET: OnceLock<f32> = OnceLock::new();
    *SET.get_or_init(|| {
        let set = std::env::var("VICTORY_AMBIENT_AIR").unwrap_or_default();
        set.trim().parse().ok().filter(|v: &f32| v.is_finite() && *v > 0.0).unwrap_or(0.0)
    })
}

/// The most missed screen-space reflections may carry, as a multiple of the
/// surrounding/visible light (`VICTORY_AMBIENT_REFLECTION=<multiple>`, `0`: off).
fn reflection() -> f32 {
    static SET: OnceLock<f32> = OnceLock::new();
    *SET.get_or_init(|| match std::env::var("VICTORY_AMBIENT_REFLECTION") {
        Ok(set) => set.trim().parse().ok().filter(|v: &f32| v.is_finite() && *v >= 0.0).unwrap_or(2.0),
        Err(_) => 2.0,
    })
}

/// The most the particle light atlas may carry, as a multiple of the slow room
/// average light (`VICTORY_AMBIENT_PARTICLES=<multiple>`, `0`: off).
fn particles() -> f32 {
    static SET: OnceLock<f32> = OnceLock::new();
    *SET.get_or_init(|| match std::env::var("VICTORY_AMBIENT_PARTICLES") {
        Ok(set) => set.trim().parse().ok().filter(|v: &f32| v.is_finite() && *v >= 0.0).unwrap_or(1.5),
        Err(_) => 1.5,
    })
}

pub(crate) fn particles_on() -> bool {
    particles() > 0.0
}

fn skip_sky_miss_from(skip: Option<&std::ffi::OsStr>, keep: Option<&std::ffi::OsStr>) -> bool {
    if keep.is_some_and(|v| v == "1") {
        return false;
    }
    skip.is_some_and(|v| v == "1") && !crate::pipeline::builder_runs()
}

/// Whether opaque and alpha surfaces' sky-miss pass (`CS_RayMiss`) is left out
/// without BVH (`VICTORY_RAYMISS_SKIP=1`, default off so outdoor cars/asphalt
/// keep native sky reflections; `VICTORY_RAYMISS_KEEP=1` forces it on).
pub(crate) fn skip_sky_miss() -> bool {
    static SKIP: OnceLock<bool> = OnceLock::new();
    *SKIP.get_or_init(|| {
        skip_sky_miss_from(
            std::env::var_os("VICTORY_RAYMISS_SKIP").as_deref(),
            std::env::var_os("VICTORY_RAYMISS_KEEP").as_deref(),
        )
    })
}

fn parse_factor(var: &str, default: f32, max: f32) -> f32 {
    std::env::var(var)
        .ok()
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map_or(default, |v| v.min(max))
}

/// Upper bound multiple on resolved indirect light relative to the local estimate
/// (`VICTORY_AMBIENT_MOST`, default 12.0).
fn most_factor() -> f32 {
    static SET: OnceLock<f32> = OnceLock::new();
    *SET.get_or_init(|| parse_factor("VICTORY_AMBIENT_MOST", 12.0, 1.0e3))
}

/// Per-channel hue cap relative to luma on the indirect estimate
/// (`VICTORY_AMBIENT_HUE`, default 1.6; 0 disables).
fn hue_factor() -> f32 {
    static SET: OnceLock<f32> = OnceLock::new();
    *SET.get_or_init(|| parse_factor("VICTORY_AMBIENT_HUE", 1.6, 100.0))
}

/// Cool moonlight floor in dark outdoor scenes (`VICTORY_AMBIENT_NIGHT`, default 0.05; 0 disables).
fn night_factor() -> f32 {
    static SET: OnceLock<f32> = OnceLock::new();
    *SET.get_or_init(|| parse_factor("VICTORY_AMBIENT_NIGHT", 0.05, 1.0e3))
}

/// Chromatic probe-garbage scrub (`VICTORY_AMBIENT_CHROMA_SCRUB=0` disables, default on).
fn chroma_scrub() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_AMBIENT_CHROMA_SCRUB").is_none_or(|v| v != "0"))
}

/// Strength and radius of the creases' shade.
fn shade() -> [f32; 2] {
    static SET: OnceLock<[f32; 2]> = OnceLock::new();
    *SET.get_or_init(|| {
        let mut shade = [1.0, 0.6];
        let set = std::env::var("VICTORY_AMBIENT_SHADE").unwrap_or_default();
        for (to, v) in shade.iter_mut().zip(set.split(',')) {
            if let Ok(v) = v.trim().parse() {
                *to = v;
            }
        }
        shade
    })
}

const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=16, b0), DescriptorTable(SRV(t0)), DescriptorTable(UAV(u0)), UAV(u1), UAV(u2)"
#define CX 32
#define CY 18
#define CELLS (CX * CY)
#define PX 80
#define PY 45
cbuffer Set : register(b0) {
    float level; float constant; float strength; float radius;
    float near; float tan_y; uint width; uint height;
    float follow; float most; float air; float refl;
    float particles; float hue; float night; uint chroma_scrub;
};
Texture2D<float> depth : register(t0);
// Cells: the light they send out (then, at CELLS, the slow mean; at
// 2 * CELLS + 1, near-surface room mean + upper-half sky openness), from
// CELLS + 1 to 2 * CELLS where they are.
RWStructuredBuffer<float4> cells : register(u1);
// Three a point: red, green and blue, each a mean and a direction.
RWStructuredBuffer<float4> points : register(u2);
static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);

float3 unpack(uint v) {
    return float3(v & 511, (v >> 9) & 511, (v >> 18) & 511) * exp2(float(v >> 27) - 24.0);
}
uint pack(float3 c) {
    c = clamp(c, 0.0, 65408.0);
    float top = max(c.r, max(c.g, c.b));
    int e = clamp(int(floor(log2(max(top, 1e-9)))) + 16, 0, 31);
    float scale = exp2(float(24 - e));
    if (top * scale >= 511.5) { e = min(e + 1, 31); scale = exp2(float(24 - e)); }
    uint3 m = min(uint3(c * scale + 0.5), 511u);
    return m.r | (m.g << 9) | (m.b << 18) | (uint(e) << 27);
}

// The point seen at a texel, in metres from the eye (x right, y up, z away).
float3 seen(int2 p, float2 size) {
    float d = depth.Load(int3(clamp(p, int2(0, 0), int2(size) - 1), 0));
    float z = min(near / max(d, 1e-7), 1000.0);
    float2 ndc = (float2(p) + 0.5) / size * 2.0 - 1.0;
    return float3(ndc.x * tan_y * size.x / size.y * z, -ndc.y * tan_y * z, z);
}

// Bilinear interpolation of `seen_there` across the coarse (PX, PY) probe grid.
float3 sample_seen_there(float2 uv) {
    float2 g = clamp(uv * float2(PX, PY) - 0.5, float2(0.0, 0.0), float2(PX - 1, PY - 1));
    int2 g0 = int2(floor(g));
    float2 f = g - float2(g0);
    float3 acc = 0.0;
    for (int k = 0; k < 4; k++) {
        int2 q = min(g0 + int2(k & 1, k >> 1), int2(PX - 1, PY - 1));
        uint at0 = (q.y * PX + q.x) * 3;
        float3 s = float3(points[at0].w, points[at0 + 1].w, points[at0 + 2].w);
        float w = (k & 1 ? f.x : 1.0 - f.x) * (k >> 1 ? f.y : 1.0 - f.y);
        acc += w * s;
    }
    return acc;
}

#ifdef KEEP
RWTexture2D<float3> radiance : register(u0);
[RootSignature(RS)]
[numthreads(8, 4, 1)]
void keep(uint3 at : SV_DispatchThreadID) {
    if (at.x >= CX || at.y >= CY) return;
    uint w, h;
    radiance.GetDimensions(w, h);
    float3 sum = 0;
    for (uint y = 0; y < 5; y++) for (uint x = 0; x < 5; x++) {
        uint2 p = uint2((float2(at.xy) + (float2(x, y) + 0.5) / 5.0) * float2(w, h) / float2(CX, CY));
        float3 c = max(radiance[p], 0.0);
        c = any(isnan(c)) || any(isinf(c)) ? 0.0 : c;
        // Lamps and glints count, but not for everything.
        sum += c / max(1.0, dot(c, LUMA) / 20.0);
    }
    cells[at.y * CX + at.x] = float4(sum / 25.0, 1.0);
}
[RootSignature(RS)]
[numthreads(1, 1, 1)]
void mean() {
    float3 sum = 0;
    float3 near_sum = 0;
    float near_n = 0;
    float sky_top = 0;
    float valid_top = 0;
    for (uint i = 0; i < CELLS; i++) {
        float3 rgb = cells[i].rgb;
        sum += rgb;
        float4 pos = cells[CELLS + 1 + i];
        if (pos.w > 0.0) {
            if (pos.z < 40.0) {
                near_sum += rgb;
                near_n += 1.0;
            }
            if (i < CELLS / 2) {
                valid_top += 1.0;
                if (pos.z > 40.0) sky_top += 1.0;
            }
        }
    }
    float4 was = cells[CELLS];
    float3 now = sum / CELLS;
    cells[CELLS] = float4(was.a > 0.0 ? lerp(was.rgb, now, follow) : now, 1.0);

    float3 near_now = near_n > 0.0 ? (near_sum / near_n) : now;
    float open_now = valid_top > 0.0 ? (sky_top / valid_top) : 1.0;
    float4 was_in = cells[2 * CELLS + 1];
    float3 near_rgb = was.a > 0.0 ? lerp(was_in.rgb, near_now, follow) : near_now;
    float open_val = was.a > 0.0 ? lerp(was_in.a, open_now, follow) : open_now;
    cells[2 * CELLS + 1] = float4(near_rgb, open_val);
}
#endif

#ifdef PLACE
[RootSignature(RS)]
[numthreads(8, 4, 1)]
void place(uint3 at : SV_DispatchThreadID) {
    if (at.x >= CX || at.y >= CY) return;
    float2 size = float2(width, height);
    float3 p = seen(int2((float2(at.xy) + 0.5) * size / float2(CX, CY)), size);
    cells[CELLS + 1 + at.y * CX + at.x] = float4(p, p.z * p.z);
}
#endif

#ifdef GATHER
[RootSignature(RS)]
[numthreads(8, 2, 1)]
void gather(uint3 at : SV_DispatchThreadID) {
    if (at.x >= PX || at.y >= PY) return;
    float2 size = float2(width, height);
    float3 p = seen(int2((float2(at.xy) + 0.5) * size / float2(PX, PY)), size);
    bool has_geom = false;
    float best_z = 1e9;
    [unroll] for (int sy = 0; sy < 2; sy++) {
        [unroll] for (int sx = 0; sx < 2; sx++) {
            float2 sub = float2(sx == 0 ? 0.25 : 0.75, sy == 0 ? 0.25 : 0.75);
            float3 s = seen(int2((float2(at.xy) + sub) * size / float2(PX, PY)), size);
            if (s.z < 400.0 && (!has_geom || s.z < best_z)) {
                p = s;
                best_z = s.z;
                has_geom = true;
            }
        }
    }
    float r2 = 0.25 + 0.0025 * p.z * p.z;
    float whole = 0;
    float3 toward = 0, light = 0, red = 0, green = 0, blue = 0;
    for (uint i = 0; i < CELLS; i++) {
        float4 c = cells[CELLS + 1 + i];
        float3 L = cells[i].rgb;
        float3 d = c.xyz - p;
        float dd = dot(d, d);
        float w = c.w / (dd + r2);
        float3 dir = d / sqrt(dd + 0.25 * r2);
        whole += w;
        toward += w * dir;
        light += w * L;
        red += w * L.r * dir;
        green += w * L.g * dir;
        blue += w * L.b * dir;
    }
    whole = max(whole, 1e-6);
    light /= whole;
    toward /= whole;
    uint at0 = (at.y * PX + at.x) * 3;
    points[at0] = float4(red / whole - light.r * toward, light.r);
    points[at0 + 1] = float4(green / whole - light.g * toward, light.g);
    points[at0 + 2] = float4(blue / whole - light.b * toward, light.b);
    points[PX * PY * 3 + at.y * PX + at.x] = float4(p.z, 0.0, 0.0, 0.0);
}
#endif

#ifdef AIR
RWTexture3D<float3> scattered : register(u0);
// No more than a multiple of the light around: of the room as the last
// seconds showed it, and of the surface seen in this direction (towards a
// window the air outside may be as bright as the sky is).
[RootSignature(RS)]
[numthreads(8, 8, 2)]
void clear_air(uint3 at : SV_DispatchThreadID) {
    uint w, h, d;
    scattered.GetDimensions(w, h, d);
    if (at.x >= w || at.y >= h || at.z >= d) return;
    float3 seen_there = sample_seen_there((float2(at.xy) + 0.5) / float2(w, h));
    float far = float(at.z) / float(d);
    float cap = air * lerp(dot(cells[CELLS].rgb, LUMA), dot(seen_there, LUMA), far);
    float3 c = scattered[at];
    float has = dot(c, LUMA);
    if (has > cap) scattered[at] = c * (cap / has);
}
#endif

#ifdef RAISE
RWTexture2D<uint> light : register(u0);
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void raise(uint3 at : SV_DispatchThreadID) {
    float2 size = float2(width, height);
    if (at.x >= width || at.y >= height) return;
    int2 p = int2(at.xy);
    float3 c = seen(p, size);
    float3 l = seen(p + int2(-1, 0), size), r = seen(p + int2(1, 0), size);
    float3 u = seen(p + int2(0, -1), size), d = seen(p + int2(0, 1), size);
    float3 dx = abs(l.z - c.z) < abs(r.z - c.z) ? c - l : r - c;
    float3 dy = abs(u.z - c.z) < abs(d.z - c.z) ? c - u : d - c;
    float3 n = normalize(cross(dy, dx) + float3(0, 0, -1e-9));
    if (dot(n, c) > 0.0) n = -n;
    // How open it is (as in beloooo's cd9f78ce).
    float open = 1.0;
    float px = min(radius * size.y / (2.0 * tan_y * c.z), 48.0);
    float noise = frac(52.9829189 * frac(dot(float2(p), float2(0.06711056, 0.00583715))));
    if (strength > 0.0 && px >= 1.5 && c.z < 400.0) {
        float sum = 0.0;
        const int N = 4;
        float s0, c0;
        sincos(noise * 6.2831853, s0, c0);
        float2 dir = float2(c0, s0);
        const float2 rot = float2(-0.73736888, 0.67549029);
        for (int i = 0; i < N; i++) {
            float2 o = dir * (sqrt((i + 0.5) / N) * px);
            float3 v = seen(p + int2(round(o)), size) - c;
            float vv = dot(v, v);
            float over = dot(v, n) - 0.004 * c.z - 0.005;
            sum += max(over, 0.0) / sqrt(vv + 1e-6) * saturate(1.0 - vv / (radius * radius));
            dir = float2(dir.x * rot.x - dir.y * rot.y, dir.x * rot.y + dir.y * rot.x);
        }
        open = saturate(1.0 - strength * 2.0 * sum / N);
    }
    float3 found;
    if (constant > 0.0) {
        found = float3(1.0, 0.98, 0.94) * constant * open;
        light[p] = pack(found);
        return;
    }
    // Between the four points around, those at its own depth first; which
    // four is dithered a little.
    float2 g = (float2(p) + 0.5) / size * float2(PX, PY) - 0.5 + (noise - 0.5) * 0.5;
    int2 g0 = int2(floor(g));
    float2 f = g - float2(g0);
    float4 sr = 0, sg = 0, sb = 0;
    float sum = 0;
    for (int k = 0; k < 4; k++) {
        int2 q = clamp(g0 + int2(k & 1, k >> 1), int2(0, 0), int2(PX, PY) - 1);
        float z = points[PX * PY * 3 + q.y * PX + q.x].x;
        if (c.z < 400.0 && z >= 400.0) continue;
        float2 b = float2(k & 1 ? f.x : 1 - f.x, k >> 1 ? f.y : 1 - f.y);
        float w = (b.x * b.y + 1e-3) / (0.02 + abs(z - c.z) / c.z);
        uint at0 = (q.y * PX + q.x) * 3;
        sr += w * points[at0];
        sg += w * points[at0 + 1];
        sb += w * points[at0 + 2];
        sum += w;
    }
    if (sum > 1e-6) {
        float3 all = float3(sr.w, sg.w, sb.w) / sum;
        found = all + 1.2 * float3(dot(sr.xyz, n), dot(sg.xyz, n), dot(sb.xyz, n)) / sum;
        found = clamp(found, 0.2 * all, 2.5 * all);
    } else {
        found = cells[CELLS].rgb;
    }
    found = lerp(found, cells[CELLS].rgb, 0.2) * level * open;
    found = (any(isnan(found)) || any(isinf(found))) ? 0.0 : max(found, 0.0);
    if (hue > 0.0) found = min(found, hue * dot(found, LUMA) + 1e-6);
    float indoor = cells[CELLS].a > 0.0 ? 1.0 - smoothstep(0.12, 0.35, cells[2 * CELLS + 1].a) : 0.0;
    float3 was = unpack(light[p]);
    was = (any(isnan(was)) || any(isinf(was))) ? 0.0 : max(was, 0.0);
    // Always scrub impossible magenta probe garbage; gate blue/green/cyan
    // suppression on `indoor` so exterior shadows retain natural blue sky GI.
    if (was.g < 0.35 * min(was.r, was.b) && max(was.r, was.b) > 0.02) was = 0.0;
    if (indoor > 0.05) {
        bool bad_chroma = was.b > 2.5 * was.g && was.b > was.r && was.b > 0.02;
        if (chroma_scrub != 0) {
            bad_chroma = bad_chroma
                || (was.g > 2.5 * max(was.r, was.b) && was.g > 0.02)
                || (was.r < 0.35 * min(was.g, was.b) && max(was.g, was.b) > 0.02);
        }
        if (bad_chroma) was = lerp(was, 0.0, indoor);
    }
    // What the program left counts as far as it can be true: the sky's light
    // outdoors, not the blocks of other memory. Tighten the ceiling near
    // foreground/sky depth discontinuities to suppress 16px probe tile blocks.
    float edge_z = max(max(abs(l.z - c.z), abs(r.z - c.z)), max(abs(u.z - c.z), abs(d.z - c.z))) / max(c.z, 0.1);
    float edge = smoothstep(0.15, 0.6, edge_z);
    float eff_most = lerp(most, 1.35, edge);
    float top = max(dot(found, LUMA) * eff_most, 1e-6);
    float has = dot(was, LUMA);
    was *= min(1.0, top / max(has, 1e-6));
    float3 now = max(was, found);
    if (night > 0.0) now = max(now, float3(0.937, 1.012, 1.065) * night * open);
    light[p] = pack(now);
}
#endif

#if defined(REFLECTION) || defined(REFLECTION_PACKED)
float3 filter_reflection(uint2 xy, uint w, uint h, float3 c, inout bool changed) {
    float3 seen_there = sample_seen_there((float2(xy) + 0.5) / float2(w, h));
    float3 avg = cells[CELLS].rgb;
    float4 room_in = cells[2 * CELLS + 1];
    float indoor = cells[CELLS].a > 0.0 ? 1.0 - smoothstep(0.12, 0.35, room_in.a) : 0.0;
    float room_luma = dot(avg, LUMA);
    float seen_luma = dot(seen_there, LUMA);
    float3 near_avg = room_in.rgb;
    float near_luma = dot(near_avg, LUMA);
    float out_ref_luma = max(room_luma, seen_luma);
    float in_ref_luma = min(near_luma, max(seen_luma, near_luma * 0.5));
    float ref_luma = lerp(out_ref_luma, in_ref_luma, indoor);
    float3 out_room = seen_luma > room_luma ? seen_there : avg;
    float3 in_room = seen_luma < near_luma ? seen_there : near_avg;
    float3 room = lerp(out_room, in_room, indoor);
    float eff_refl = lerp(refl, min(refl, 0.10), indoor);
    float cap = constant > 0.0 ? constant : max(ref_luma * eff_refl, 1e-6);

    if (indoor > 0.0 && constant == 0.0) {
        float rg = max(c.r, c.g);
        float blue_excess = saturate((c.b - rg) / max(c.b, 1e-4));
        float room_rg = max(near_avg.r, near_avg.g);
        float room_blue = saturate((near_avg.b - room_rg) / max(near_avg.b, 1e-4));
        float sky_tint = saturate((blue_excess - room_blue) * 3.0) * indoor;
        float has0 = dot(c, LUMA);
        float near_has = max(near_luma, 1e-6);
        float sheen = saturate((has0 - near_has * 0.15) / max(has0, 1e-6)) * indoor;
        float atten = max(sky_tint, sheen * 0.85);
        if (atten > 0.0) {
            float3 warm_room = near_avg * min(has0 / near_has, 0.35);
            c = lerp(c, warm_room * 0.45, atten);
            changed = true;
        }
    }
    float has = dot(c, LUMA);
    if (has > cap) {
        float t = max(saturate((has - cap) / max(has, 1e-6)), indoor * 0.90);
        float3 scaled = c * (cap / has);
        float room_has = dot(room, LUMA);
        float3 neutral = constant > 0.0 ? float3(1.0, 0.98, 0.94) * cap : (room_has > 1e-6 ? room * (cap / room_has) : 0.0);
        c = lerp(scaled, neutral, t);
        changed = true;
    }
    return c;
}
#endif

#ifdef REFLECTION
RWTexture2D<float3> reflection_tex : register(u0);
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void clamp_reflection(uint3 at : SV_DispatchThreadID) {
    uint w, h;
    reflection_tex.GetDimensions(w, h);
    if (at.x >= w || at.y >= h) return;
    float3 orig = reflection_tex[at.xy];
    bool changed = any(isnan(orig)) || any(isinf(orig)) || orig.r < 0.0 || orig.g < 0.0 || orig.b < 0.0;
    float3 c = changed ? (any(isnan(orig)) || any(isinf(orig)) ? 0.0 : max(orig, 0.0)) : orig;
    c = filter_reflection(at.xy, w, h, c, changed);
    if (changed) reflection_tex[at.xy] = c;
}
#endif

#ifdef REFLECTION_PACKED
RWTexture2D<uint> reflection_u32 : register(u0);
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void clamp_reflection_u32(uint3 at : SV_DispatchThreadID) {
    uint w, h;
    reflection_u32.GetDimensions(w, h);
    if (at.x >= w || at.y >= h) return;
    uint raw = reflection_u32[at.xy];
    if (raw == 0u) return;
    bool changed = false;
    float3 c = filter_reflection(at.xy, w, h, unpack(raw), changed);
    if (changed) reflection_u32[at.xy] = pack(c);
}
#endif

#ifdef PARTICLES
RWTexture2D<uint> particle_light : register(u0);
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void clamp_particles(uint3 at : SV_DispatchThreadID) {
    uint w, h;
    particle_light.GetDimensions(w, h);
    if (at.x >= w || at.y >= h) return;
    uint raw = particle_light[at.xy];
    if (raw == 0u) return;
    float3 avg = cells[CELLS].rgb;
    float room_luma = dot(avg, LUMA);
    float cap = constant > 0.0 ? constant : max(room_luma * particles, 1e-6);
    float3 c = unpack(raw);
    float has = dot(c, LUMA);
    if (has > cap) {
        float t = saturate((has - cap) / max(has, 1e-6));
        float3 scaled = c * (cap / has);
        float3 neutral = constant > 0.0 ? float3(1.0, 0.98, 0.94) * cap : (room_luma > 1e-6 ? avg * (cap / room_luma) : 0.0);
        particle_light[at.xy] = pack(lerp(scaled, neutral, t));
    }
}
#endif

#ifdef MISS_DAMP
RWTexture2D<float3> reflected : register(u0);
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void damp_miss(uint3 at : SV_DispatchThreadID) {
    uint w, h;
    reflected.GetDimensions(w, h);
    if (at.x >= w || at.y >= h) return;
    float indoor = cells[CELLS].a > 0.0 ? 1.0 - smoothstep(0.12, 0.35, cells[2 * CELLS + 1].a) : 0.0;
    if (indoor <= 0.01) return;
    float3 sky = reflected[at.xy];
    sky = (any(isnan(sky)) || any(isinf(sky))) ? 0.0 : max(sky, 0.0);
    float3 near_avg = cells[2 * CELLS + 1].rgb;
    float near_luma = max(dot(near_avg, LUMA), 1e-6);
    float3 room = near_avg * 0.15;
    float cap = near_luma * 0.15;
    float has = dot(sky, LUMA);
    float3 clamped = has > cap ? room : min(sky, room);
    reflected[at.xy] = lerp(sky, clamped, indoor);
}
#endif
"#;

/// Bytes of the cells' buffer and of the points'.
const CELLS: u64 = 32 * 18;
const CELL_BYTES: u64 = (2 * CELLS + 2) * 16;
const POINT_BYTES: u64 = 80 * 45 * 64;

struct Pass {
    root: ID3D12RootSignature,
    keep: ID3D12PipelineState,
    mean: ID3D12PipelineState,
    place: ID3D12PipelineState,
    gather: ID3D12PipelineState,
    raise: ID3D12PipelineState,
    air: ID3D12PipelineState,
    reflection: ID3D12PipelineState,
    reflection_u32: ID3D12PipelineState,
    particles: ID3D12PipelineState,
    miss: ID3D12PipelineState,
    cells: ID3D12Resource,
    points: ID3D12Resource,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn make(device: &ID3D12Device, buffer: impl Fn(u64) -> Option<ID3D12Resource>) -> windows::core::Result<Pass> {
    let mut root: Option<ID3D12RootSignature> = None;
    let mut pipeline = |part: &str, entry| -> windows::core::Result<ID3D12PipelineState> {
        let code = crate::host::compile(&format!("#define {part}\n{SOURCE}"), entry, s!("cs_5_1"))?;
        // SAFETY: the root signature is inside the shader; plain creations.
        unsafe {
            if root.is_none() {
                root = Some(device.CreateRootSignature(0, &code)?);
            }
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            device.CreateComputePipelineState(&desc)
        }
    };
    let keep = pipeline("KEEP", s!("keep"))?;
    let mean = pipeline("KEEP", s!("mean"))?;
    let place = pipeline("PLACE", s!("place"))?;
    let gather = pipeline("GATHER", s!("gather"))?;
    let raise = pipeline("RAISE", s!("raise"))?;
    let air = pipeline("AIR", s!("clear_air"))?;
    let reflection = pipeline("REFLECTION", s!("clamp_reflection"))?;
    let reflection_u32 = pipeline("REFLECTION_PACKED", s!("clamp_reflection_u32"))?;
    let particles = pipeline("PARTICLES", s!("clamp_particles"))?;
    let miss = pipeline("MISS_DAMP", s!("damp_miss"))?;
    let made = |bytes| buffer(bytes).ok_or_else(windows::core::Error::empty);
    Ok(Pass {
        root: root.ok_or_else(windows::core::Error::empty)?,
        keep,
        mean,
        place,
        gather,
        raise,
        air,
        reflection,
        reflection_u32,
        particles,
        miss,
        cells: made(CELL_BYTES)?,
        points: made(POINT_BYTES)?,
    })
}

fn pass() -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| {
        let host = host()?;
        make(&host.device, |bytes| host.uav_buffer(bytes))
            .inspect_err(|e| tracing::warn!(error = %e, "no stand-in for the indirect light"))
            .ok()
    })
    .as_ref()
}

fn uav_barrier(list: &ID3D12GraphicsCommandList, resource: Option<&ID3D12Resource>) {
    // SAFETY: `D3D12_RESOURCE_BARRIER` holds `ManuallyDrop`; `resource` stays alive across `ResourceBarrier`.
    let p_resource = match resource {
        Some(res) => unsafe { std::mem::transmute_copy::<ID3D12Resource, Option<ID3D12Resource>>(res) },
        None => None,
    };
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                pResource: std::mem::ManuallyDrop::new(p_resource),
            }),
        },
    };
    // SAFETY: an open list.
    unsafe { list.ResourceBarrier(&[barrier]) };
}

/// Whether the light of a frame has been kept: the estimate has something
/// to begin with.
static KEPT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What the passes read and write, as views in the heap the list has set.
pub(crate) struct Views {
    /// The image the title's program just wrote.
    pub(crate) image: D3D12_GPU_DESCRIPTOR_HANDLE,
    /// Optional specular/caustics outputs of [`Role::Resolve`]: `s1+152` (f42) and `s1+192` (f26).
    pub(crate) specular_packed: Option<D3D12_GPU_DESCRIPTOR_HANDLE>,
    pub(crate) specular: Option<D3D12_GPU_DESCRIPTOR_HANDLE>,
    /// The scene's depth, for [`Role::Resolve`].
    pub(crate) depth: Option<D3D12_GPU_DESCRIPTOR_HANDLE>,
    /// The size of the image, and how many slices it has.
    pub(crate) size: [u32; 2],
    pub(crate) slices: u32,
}

/// After the title's program of that role, in `list` with the program's view
/// heap set. Replaces the list's compute root signature and pipeline; false
/// if it recorded nothing.
pub(crate) fn after(list: &HostList, role: Role, views: &Views) -> bool {
    use std::sync::atomic::Ordering;
    let Some(pass) = pass() else {
        return false;
    };
    let (level, constant) = match set() {
        Set::Off => return false,
        Set::Estimate(level) => (level, 0.0f32),
        Set::Constant(level) => (0.0, level),
    };
    if role != Role::Radiance && constant == 0.0 && !KEPT.load(Ordering::Relaxed) {
        return false;
    }
    if role == Role::Air && (constant > 0.0 || air() == 0.0) {
        return false;
    }
    if role == Role::Reflection && reflection() == 0.0 {
        return false;
    }
    if role == Role::Particles && particles() == 0.0 {
        return false;
    }
    if role == Role::Miss && reflection() == 0.0 {
        return false;
    }
    static SAID: Mutex<u32> = Mutex::new(0);
    {
        let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
        if *said < 10 {
            *said += 1;
            tracing::info!(?role, size = ?views.size, level, constant, "a stand-in for the indirect light");
        }
    }
    list.keep(&pass.cells);
    list.keep(&pass.points);
    let [strength, radius] = shade();
    let floats = [level, constant, strength, radius, 0.1, 0.45];
    let mut words = [0u32; 16];
    for (to, v) in words.iter_mut().zip(floats) {
        *to = v.to_bits();
    }
    words[6] = views.size[0];
    words[7] = views.size[1];
    words[8] = 0.04f32.to_bits();
    words[9] = most_factor().to_bits();
    words[10] = air().to_bits();
    words[11] = reflection().to_bits();
    words[12] = particles().to_bits();
    words[13] = hue_factor().to_bits();
    words[14] = night_factor().to_bits();
    words[15] = u32::from(chroma_scrub());
    let l = &list.list;
    // SAFETY: an open list with the heap of the views set; the title's
    // program has just used the views, so their textures are in the states
    // these views need; buffers the list keeps.
    unsafe {
        uav_barrier(l, None);
        l.SetComputeRootSignature(&pass.root);
        l.SetComputeRoot32BitConstants(0, 16, words.as_ptr().cast(), 0);
        if let Some(depth) = views.depth {
            l.SetComputeRootDescriptorTable(1, depth);
        }
        l.SetComputeRootDescriptorTable(2, views.image);
        l.SetComputeRootUnorderedAccessView(3, pass.cells.GetGPUVirtualAddress());
        l.SetComputeRootUnorderedAccessView(4, pass.points.GetGPUVirtualAddress());
        let run = |pso: &ID3D12PipelineState, x, y, z, barrier_res: Option<&ID3D12Resource>| {
            l.SetPipelineState(pso);
            l.Dispatch(x, y, z);
            uav_barrier(l, barrier_res);
        };
        match role {
            Role::Radiance => {
                run(&pass.keep, 4, 5, 1, Some(&pass.cells));
                run(&pass.mean, 1, 1, 1, Some(&pass.cells));
                KEPT.store(true, Ordering::Relaxed);
            }
            Role::Air => {
                run(&pass.air, views.size[0].div_ceil(8), views.size[1].div_ceil(8), views.slices.div_ceil(2), None);
                list.clear_gpu_dirty();
            }
            Role::Reflection => {
                run(&pass.reflection, views.size[0].div_ceil(8), views.size[1].div_ceil(8), 1, None);
                list.clear_gpu_dirty();
            }
            Role::Particles => {
                run(&pass.particles, views.size[0].div_ceil(8), views.size[1].div_ceil(8), 1, None);
                list.clear_gpu_dirty();
            }
            Role::Resolve => {
                if constant == 0.0 {
                    run(&pass.place, 4, 5, 1, Some(&pass.cells));
                    run(&pass.gather, 10, 23, 1, Some(&pass.points));
                }
                let gx = views.size[0].div_ceil(8);
                let gy = views.size[1].div_ceil(8);
                run(&pass.raise, gx, gy, 1, None);
                if reflection() > 0.0 {
                    if let Some(specular_packed) = views.specular_packed {
                        l.SetComputeRootDescriptorTable(2, specular_packed);
                        run(&pass.reflection_u32, gx, gy, 1, None);
                    }
                    if let Some(specular) = views.specular {
                        l.SetComputeRootDescriptorTable(2, specular);
                        run(&pass.reflection, gx, gy, 1, None);
                    }
                }
                list.clear_gpu_dirty();
            }
            Role::Miss => {
                run(&pass.miss, views.size[0].div_ceil(8), views.size[1].div_ceil(8), 1, None);
                list.clear_gpu_dirty();
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings() {
        assert_eq!(parse(""), Set::Off);
        assert_eq!(parse("off"), Set::Off);
        assert_eq!(parse("0"), Set::Off);
        assert_eq!(parse("0.8"), Set::Estimate(0.8));
        assert_eq!(parse("constant:0.3"), Set::Constant(0.3));
        assert_eq!(parse("constant:nan"), Set::Off);
    }

    #[test]
    fn roles_by_name() {
        assert_eq!(role(b"..CS_ScreenProbes_TemporalResolve_a911b49c_Wrapped.."), Some(Role::Resolve));
        assert_eq!(role(b"..CS_CacheScreenSpaceRadiance_eed2fc35.."), Some(Role::Radiance));
        assert_eq!(role(b"CS_AccumulateLocalLightInscatteringVolume_7e2f5eef"), Some(Role::Air));
        assert_eq!(role(b"sr_tracing:CS_ResolveScreenSpace_130d3d04"), Some(Role::Reflection));
        assert_eq!(role(b"..ptfx_CS_lightAtlas_NonLocalLights_Sprite_7939318e_Wrapped.."), Some(Role::Particles));
        assert_eq!(role(b"..ptfx_CS_lightAtlas_Sprite_7939318e_Wrapped.."), Some(Role::Particles));
        assert_eq!(role(b"..CS_RayMiss_1234abcd_Wrapped.."), Some(Role::Miss));
        assert_eq!(role(b"..CS_RayMiss_Volumetrics_1234abcd.."), None);
        assert_eq!(role(b"CS_TemporalResolve"), None);
    }

    #[test]
    fn ambient_defaults_and_shader_constants_match_stage4_tuning() {
        assert_eq!(most_factor(), 12.0);
        assert_eq!(hue_factor(), 1.6);
        assert_eq!(night_factor(), 0.05);
        assert!(chroma_scrub());
        assert!(!skip_sky_miss_from(None, None));
        assert!(skip_sky_miss_from(Some(std::ffi::OsStr::new("1")), None));
        assert!(!skip_sky_miss_from(
            Some(std::ffi::OsStr::new("1")),
            Some(std::ffi::OsStr::new("1"))
        ));
        assert!(SOURCE.contains("num32BitConstants=16"));
        assert!(SOURCE.contains("float hue; float night; uint chroma_scrub;"));
        assert!(SOURCE.contains("if (indoor > 0.05)"));
        assert!(SOURCE.contains("void damp_miss"));
    }

    /// The passes compile with the system's compiler and the host takes them.
    #[test]
    fn the_passes_build() {
        assert_eq!(CELL_BYTES, (2 * CELLS + 2) * 16);
        let Some(host) = host() else {
            return;
        };
        make(&host.device, |bytes| host.uav_buffer(bytes)).expect("the passes");
    }
}
