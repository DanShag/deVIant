//! Pure D3D12 compute Motion-Vector Frame Generation (`VICTORY_MVFG`).
//!
//! Ported from `skuza/vodka` / `cicicitroen/pascal-gtx10` (`larp-gpu/src/mvfg.rs`,
//! GPL-3.0-or-later; compute shader rules originally ported from `ps5-mvfg`).
//!
//! Uses only D3D12 compute (`cs_5_1` via `D3DCompile`) and the depth + motion
//! vectors already passed to [`crate::fsr::dispatch`], with zero vendor DLLs,
//! so it runs on Pascal/Volta/Polaris/Vega/RDNA1 and modern GPUs alike.
//! On Series S two-plane presentation (`present_planes`), MVFG interpolates the
//! HUDless base scene and the host two-plane composer redraws the unwarped
//! HUD overlay cleanly onto every generated and real frame.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::{HostList, transition};

const SOURCE: &str = include_str!("mvfg.hlsl");

/// Maximum generated intermediate frames per real title frame (up to 6x FPS).
pub(crate) const MOST: u32 = 5;

/// Pyramid levels below render size (7 textures total).
const LEVELS: usize = 6;

/// Descriptor table layout per generated frame: t0-t5, u0 (dilated), u1 (keys),
/// u2-u8 (pyramid levels), u9 (output).
const TABLE: u32 = 16;
const SRVS: u32 = 6;

/// Ring capacity of descriptor tables inside MVFG's shader-visible heap.
const TABLES: u32 = 96;

/// Staging slot ring capacity for depth + motion vectors copied in `fsr::dispatch`.
const STAGING_SLOTS: usize = 3;

const CONSTANTS: u32 = 16;

const CLEAR: usize = 0;
const PREP: usize = 1;
const KEYS: usize = 2;
const SCATTER: usize = 3;
const DOWN: usize = 4;
const UP: usize = 5;
const RESOLVE: usize = 6;
const PASSES: usize = 7;

const F_DEPTH_INVERTED: u32 = 1;
const F_HDR: u32 = 2;
const F_SHOW_B: u32 = 4;

/// Parses `VICTORY_MVFG` into generated intermediate frame count (`0..=MOST`).
pub(crate) fn parse_mvfg_env(raw: Option<&str>) -> u32 {
    let Some(raw) = raw else { return 0 };
    let v = raw.trim().to_ascii_lowercase();
    match v.as_str() {
        "" | "0" | "off" | "false" | "no" | "1x" => 0,
        "1" | "on" | "true" | "yes" | "2" | "2x" => 1,
        "3" | "3x" => 2,
        "4" | "4x" => 3,
        "5" | "5x" => 4,
        "6" | "6x" => MOST,
        other => {
            if let Some(n) = other
                .strip_suffix('x')
                .and_then(|s| s.parse::<u32>().ok())
                .or_else(|| other.parse::<u32>().ok())
            {
                n.saturating_sub(1).min(MOST)
            } else {
                0
            }
        }
    }
}

/// Number of intermediate frames generated per real title frame (`0` = disabled).
pub(crate) fn generated_count() -> u32 {
    static COUNT: OnceLock<u32> = OnceLock::new();
    *COUNT.get_or_init(|| {
        let count = parse_mvfg_env(std::env::var("VICTORY_MVFG").ok().as_deref());
        if count > 0 {
            tracing::info!(
                multiplier = count + 1,
                generated_per_frame = count,
                pace = pace_enabled(),
                "MVFG pure compute frame generation enabled (VICTORY_MVFG)"
            );
        }
        count
    })
}

pub(crate) fn enabled() -> bool {
    generated_count() > 0
}

/// Whether asynchronous frame pacing between generated and real frames is active
/// (`VICTORY_MVFG_PACE=0` disables sleep pacing and presents back-to-back).
pub(crate) fn pace_enabled() -> bool {
    static PACE: OnceLock<bool> = OnceLock::new();
    *PACE.get_or_init(|| std::env::var_os("VICTORY_MVFG_PACE").is_none_or(|v| v != "0"))
}

fn parse_switches(raw: Option<&str>) -> u32 {
    let Some(list) = raw else { return 0 };
    let mut flags = 0;
    for name in list.split(',').map(str::trim) {
        flags |= match name {
            "nogap" => 8,
            "noedge" => 16,
            "noshade" => 32,
            "nocore" => 64,
            "noboth" => 128,
            "mvflip" => 256,
            "nofringe" => 0x8000_0000,
            _ => 0,
        };
    }
    flags
}

fn switches() -> u32 {
    static FLAGS: OnceLock<u32> = OnceLock::new();
    *FLAGS.get_or_init(|| {
        let raw = std::env::var("VICTORY_MVFG_OFF").ok();
        let flags = parse_switches(raw.as_deref());
        if flags != 0 {
            tracing::info!(
                flags = format_args!("{flags:#x}"),
                "MVFG frame generation: rules disabled by VICTORY_MVFG_OFF"
            );
        }
        flags
    })
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Constants {
    rsz: [u32; 2],
    rsz_a: [u32; 2],
    osz: [u32; 2],
    vscale: [f32; 2],
    vscale_a: [f32; 2],
    t: f32,
    level: u32,
    flags: u32,
    near: f32,
    far: f32,
    pad: u32,
}
const _: () = assert!(size_of::<Constants>() == CONSTANTS as usize * 4);

/// Captured per-frame motion inputs copied cleanly into MVFG's own rest-state textures.
#[derive(Clone)]
pub(crate) struct CapturedInputs {
    pub depth: ID3D12Resource,
    pub vectors: ID3D12Resource,
    pub render: [u32; 2],
    pub vectors_scale: [f32; 2],
    pub planes: [f32; 2],
    pub depth_inverted: bool,
    pub reset: bool,
}

#[derive(Default)]
struct StagingRing {
    slots: [Option<(ID3D12Resource, ID3D12Resource)>; STAGING_SLOTS],
    next: usize,
}

static STAGING: Mutex<StagingRing> = Mutex::new(StagingRing {
    slots: [None, None, None],
    next: 0,
});
static CAPTURED: Mutex<VecDeque<CapturedInputs>> = Mutex::new(VecDeque::new());

pub(crate) static DISPLAYED_FRAMES: AtomicU64 = AtomicU64::new(0);
pub(crate) static GENERATED_FRAMES: AtomicU64 = AtomicU64::new(0);

/// Records GPU copies of the upscaler's depth and motion vectors (both already
/// in `D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE`) for MVFG on present.
#[allow(clippy::too_many_arguments)]
pub(crate) fn capture_inputs(
    list: &HostList,
    depth: &ID3D12Resource,
    vectors: &ID3D12Resource,
    render: [u32; 2],
    vectors_scale: [f32; 2],
    planes: [f32; 2],
    depth_inverted: bool,
    reset: bool,
) {
    if !enabled() {
        return;
    }
    let like = |r: &ID3D12Resource| {
        // SAFETY: live D3D12 resource.
        let mut d = unsafe { r.GetDesc() };
        d.Alignment = 0;
        d.Flags &= D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
        d
    };
    let fits = |ours: &ID3D12Resource, theirs: &ID3D12Resource| {
        // SAFETY: live D3D12 resources.
        let (a, b) = unsafe { (ours.GetDesc(), theirs.GetDesc()) };
        (a.Width, a.Height, a.Format) == (b.Width, b.Height, b.Format)
    };
    let (depth_copy, vectors_copy) = {
        let mut ring = STAGING.lock().unwrap_or_else(|e| e.into_inner());
        let idx = ring.next % STAGING_SLOTS;
        ring.next = ring.next.wrapping_add(1);
        let reuse = ring.slots[idx]
            .as_ref()
            .filter(|(d, v)| fits(d, depth) && fits(v, vectors))
            .cloned();
        match reuse {
            Some(pair) => pair,
            None => {
                let Ok(d_res) =
                    make_resource(&like(depth), HISTORY_REST, "mvfg staging depth")
                else {
                    return;
                };
                let Ok(v_res) =
                    make_resource(&like(vectors), HISTORY_REST, "mvfg staging vectors")
                else {
                    return;
                };
                let pair = (d_res, v_res);
                ring.slots[idx] = Some(pair.clone());
                pair
            }
        }
    };
    // SAFETY: `list.list` is open; `depth` and `vectors` are in
    // `NON_PIXEL_SHADER_RESOURCE`; `depth_copy` and `vectors_copy` rest in
    // `NON_PIXEL_SHADER_RESOURCE` (`HISTORY_REST`).
    unsafe {
        list.list.ResourceBarrier(&[
            transition(
                depth,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            ),
            transition(
                vectors,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            ),
            transition(
                &depth_copy,
                HISTORY_REST,
                D3D12_RESOURCE_STATE_COPY_DEST,
            ),
            transition(
                &vectors_copy,
                HISTORY_REST,
                D3D12_RESOURCE_STATE_COPY_DEST,
            ),
        ]);
        list.list.CopyResource(&depth_copy, depth);
        list.list.CopyResource(&vectors_copy, vectors);
        list.list.ResourceBarrier(&[
            transition(
                depth,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            ),
            transition(
                vectors,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            ),
            transition(
                &depth_copy,
                D3D12_RESOURCE_STATE_COPY_DEST,
                HISTORY_REST,
            ),
            transition(
                &vectors_copy,
                D3D12_RESOURCE_STATE_COPY_DEST,
                HISTORY_REST,
            ),
        ]);
    }
    list.hold(Box::new((depth_copy.clone(), vectors_copy.clone())));

    static LOGGED_INPUTS: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    if !LOGGED_INPUTS.swap(true, Relaxed) {
        // SAFETY: live resources.
        let (dd, vd) = unsafe { (depth.GetDesc(), vectors.GetDesc()) };
        tracing::info!(
            render = format_args!("{}x{}", render[0], render[1]),
            vectors_scale = format_args!("{:.2},{:.2}", vectors_scale[0], vectors_scale[1]),
            planes = format_args!("{:.3},{:.1}", planes[0], planes[1]),
            depth_inverted,
            depth_fmt = dd.Format.0,
            vectors_fmt = vd.Format.0,
            "MVFG: capturing upscaler depth and motion vectors"
        );
    }

    let mut q = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    let mut item = CapturedInputs {
        depth: depth_copy,
        vectors: vectors_copy,
        render,
        vectors_scale,
        planes,
        depth_inverted,
        reset,
    };
    while q.len() >= 4 {
        if let Some(dropped) = q.pop_front() {
            item.reset |= dropped.reset;
        }
    }
    q.push_back(item);
}

/// Takes the latest captured motion-vector/depth pair for presentation, folding
/// any skipped frames' `reset` flag into it so camera cuts always reset history.
pub(crate) fn take_inputs() -> Option<CapturedInputs> {
    let mut q = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    let mut latest = q.pop_back()?;
    while let Some(older) = q.pop_front() {
        latest.reset |= older.reset;
    }
    Some(latest)
}

pub(crate) struct Frame<'a> {
    pub depth: &'a ID3D12Resource,
    pub vectors: &'a ID3D12Resource,
    pub picture: &'a ID3D12Resource,
    pub outputs: &'a [ID3D12Resource],
    pub size: [u32; 2],
    pub format: DXGI_FORMAT,
    pub render: [u32; 2],
    pub vectors_scale: [f32; 2],
    pub planes: [f32; 2],
    pub depth_inverted: bool,
    pub reset: bool,
}

struct Shared {
    root: ID3D12RootSignature,
    pipelines: Vec<ID3D12PipelineState>,
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
}

// SAFETY: D3D12 root signatures, PSOs, and descriptor heaps are free-threaded.
unsafe impl Send for Shared {}
// SAFETY: free-threaded D3D12 objects.
unsafe impl Sync for Shared {}

fn shared(device: &ID3D12Device) -> Result<&'static Shared, String> {
    static SHARED: OnceLock<Result<Shared, String>> = OnceLock::new();
    SHARED
        .get_or_init(|| Shared::new(device))
        .as_ref()
        .map_err(Clone::clone)
}

impl Shared {
    fn new(device: &ID3D12Device) -> Result<Shared, String> {
        let range = |kind, count, at| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: count,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: at,
        };
        let ranges = [
            range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, SRVS, 0),
            range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, TABLE - SRVS, SRVS),
        ];
        let params = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
                        Num32BitValues: CONSTANTS,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        // SAFETY: stack structs live through `D3D12SerializeRootSignature`; blob read before drop.
        let (root, views) = unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)
                .map_err(|e| format!("mvfg root signature ({e})"))?;
            let blob = blob.ok_or("mvfg root signature (no blob)")?;
            let bytes = std::slice::from_raw_parts(
                blob.GetBufferPointer().cast::<u8>(),
                blob.GetBufferSize(),
            );
            let root: ID3D12RootSignature = device
                .CreateRootSignature(0, bytes)
                .map_err(|e| format!("mvfg root signature ({e})"))?;
            let views: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: kind,
                    NumDescriptors: TABLE * TABLES,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .map_err(|e| format!("mvfg heap ({e})"))?;
            (root, views)
        };
        let started = std::time::Instant::now();
        let mut pipelines = Vec::with_capacity(PASSES);
        for pass in 0..PASSES {
            let source = format!("#define PASS {pass}\n{SOURCE}");
            let code =
                crate::host::compile(&source, windows::core::s!("main"), windows::core::s!("cs_5_1"))
                    .map_err(|e| format!("mvfg pass {pass} compile ({e})"))?;
            // SAFETY: bytecode slice and root signature outlive `CreateComputePipelineState`.
            let pso = unsafe {
                device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: code.as_ptr().cast(),
                        BytecodeLength: code.len(),
                    },
                    ..Default::default()
                })
            }
            .map_err(|e| format!("mvfg pass {pass} pipeline ({e})"))?;
            pipelines.push(pso);
        }
        tracing::info!(
            ms = started.elapsed().as_millis() as u64,
            "MVFG frame generation: {PASSES} compute passes compiled"
        );
        // SAFETY: queries on live heap and device.
        unsafe {
            Ok(Shared {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                root,
                pipelines,
                next: AtomicU32::new(0),
            })
        }
    }
}

struct History {
    picture: ID3D12Resource,
    depth: Option<ID3D12Resource>,
    vectors: Option<ID3D12Resource>,
    render: [u32; 2],
    vectors_scale: [f32; 2],
    valid: bool,
}

pub(crate) struct Context {
    size: [u32; 2],
    format: DXGI_FORMAT,
    render: [u32; 2],
    dilated: ID3D12Resource,
    keys: ID3D12Resource,
    levels: Vec<ID3D12Resource>,
    level_size: Vec<[u32; 2]>,
    history: Mutex<History>,
}

// SAFETY: D3D12 resources are free-threaded; mutable history is behind `Mutex`.
unsafe impl Send for Context {}
// SAFETY: synchronized by `Mutex`.
unsafe impl Sync for Context {}

fn make_resource(
    desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
    what: &str,
) -> Result<ID3D12Resource, String> {
    let host = crate::host::host().ok_or("no host device")?;
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: valid heap and resource descriptions.
    unsafe {
        host.device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            desc,
            state,
            None,
            &mut made,
        )
    }
    .map_err(|e| format!("{what} could not be made ({e})"))?;
    made.ok_or_else(|| format!("{what} could not be made"))
}

pub(crate) fn texture_desc(
    size: [u32; 2],
    format: DXGI_FORMAT,
    flags: D3D12_RESOURCE_FLAGS,
) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0].max(1)),
        Height: size[1].max(1),
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Flags: flags,
        ..Default::default()
    }
}

const HISTORY_REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;

pub(crate) fn read_format(format: DXGI_FORMAT) -> DXGI_FORMAT {
    match format {
        DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_TYPELESS => DXGI_FORMAT_R32_FLOAT,
        DXGI_FORMAT_D32_FLOAT_S8X24_UINT | DXGI_FORMAT_R32G8X24_TYPELESS => {
            DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS
        }
        DXGI_FORMAT_D24_UNORM_S8_UINT | DXGI_FORMAT_R24G8_TYPELESS => {
            DXGI_FORMAT_R24_UNORM_X8_TYPELESS
        }
        DXGI_FORMAT_D16_UNORM | DXGI_FORMAT_R16_TYPELESS => DXGI_FORMAT_R16_UNORM,
        DXGI_FORMAT_R16G16_TYPELESS => DXGI_FORMAT_R16G16_FLOAT,
        DXGI_FORMAT_R32G32_TYPELESS => DXGI_FORMAT_R32G32_FLOAT,
        DXGI_FORMAT_R16G16B16A16_TYPELESS => DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_FORMAT_R8G8B8A8_TYPELESS => DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_B8G8R8A8_TYPELESS => DXGI_FORMAT_B8G8R8A8_UNORM,
        DXGI_FORMAT_R10G10B10A2_TYPELESS => DXGI_FORMAT_R10G10B10A2_UNORM,
        other => other,
    }
}

pub(crate) fn write_format(format: DXGI_FORMAT) -> DXGI_FORMAT {
    match read_format(format) {
        DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => DXGI_FORMAT_B8G8R8A8_UNORM,
        other => other,
    }
}

impl Context {
    pub(crate) fn make(
        size: [u32; 2],
        format: DXGI_FORMAT,
        render: [u32; 2],
    ) -> Result<Context, String> {
        let host = crate::host::host().ok_or("no host device")?;
        shared(&host.device)?;
        let uav = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        let state = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        let dilated = make_resource(
            &texture_desc(render, DXGI_FORMAT_R16G16B16A16_FLOAT, uav),
            state,
            "mvfg dilated motion",
        )?;
        let elements = u64::from(render[0].max(1)) * u64::from(render[1].max(1));
        let keys_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: elements * 4,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_UNKNOWN,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: uav,
            ..Default::default()
        };
        let keys = make_resource(&keys_desc, state, "mvfg scatter keys")?;
        let mut levels = Vec::with_capacity(LEVELS + 1);
        let mut level_size = Vec::with_capacity(LEVELS + 1);
        let mut s = render;
        for l in 0..=LEVELS {
            if l > 0 {
                s = [s[0].div_ceil(2).max(1), s[1].div_ceil(2).max(1)];
            }
            levels.push(make_resource(
                &texture_desc(s, DXGI_FORMAT_R16G16B16A16_FLOAT, uav),
                state,
                "mvfg motion level",
            )?);
            level_size.push(s);
        }
        let picture = make_resource(
            &texture_desc(size, read_format(format), D3D12_RESOURCE_FLAG_NONE),
            HISTORY_REST,
            "mvfg history picture",
        )?;
        Ok(Context {
            size,
            format,
            render,
            dilated,
            keys,
            levels,
            level_size,
            history: Mutex::new(History {
                picture,
                depth: None,
                vectors: None,
                render: [0, 0],
                vectors_scale: [0.0, 0.0],
                valid: false,
            }),
        })
    }

    pub(crate) fn matches(
        &self,
        size: [u32; 2],
        format: DXGI_FORMAT,
        render: [u32; 2],
    ) -> bool {
        self.size == size
            && self.format == format
            && render[0] <= self.render[0]
            && render[1] <= self.render[1]
    }

    /// Generates `f.outputs.len()` intermediate frames between history and `f.picture`.
    /// Caller ensures `f.depth`, `f.vectors`, and `f.picture` are in
    /// `NON_PIXEL_SHADER_RESOURCE`, and `f.outputs` are in `UNORDERED_ACCESS`.
    pub(crate) fn generate(&self, list: &ID3D12GraphicsCommandList, f: &Frame) -> Result<(), String> {
        let host = crate::host::host().ok_or("no host device")?;
        let device = &host.device;
        let shared = shared(device)?;
        if !self.matches(f.size, f.format, f.render) {
            return Err(format!(
                "frame ({}x{} fmt {}, render {}x{}) does not fit mvfg context",
                f.size[0], f.size[1], f.format.0, f.render[0], f.render[1]
            ));
        }
        let count = f.outputs.len().min(MOST as usize);
        if count == 0 {
            return Ok(());
        }
        let mut history = self.history.lock().unwrap_or_else(|e| e.into_inner());
        let like = |r: &ID3D12Resource| {
            // SAFETY: live resource.
            let mut d = unsafe { r.GetDesc() };
            d.Alignment = 0;
            d.Flags &= D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
            d
        };
        let fits = |ours: &Option<ID3D12Resource>, theirs: &ID3D12Resource| {
            ours.as_ref().is_some_and(|o| {
                // SAFETY: live resources.
                let (a, b) = unsafe { (o.GetDesc(), theirs.GetDesc()) };
                (a.Width, a.Height, a.Format) == (b.Width, b.Height, b.Format)
            })
        };
        if !fits(&history.depth, f.depth) || !fits(&history.vectors, f.vectors) {
            history.depth = Some(make_resource(
                &like(f.depth),
                HISTORY_REST,
                "mvfg history depth",
            )?);
            history.vectors = Some(make_resource(
                &like(f.vectors),
                HISTORY_REST,
                "mvfg history vectors",
            )?);
            history.valid = false;
        }
        let (Some(depth_a), Some(vectors_a)) = (history.depth.clone(), history.vectors.clone())
        else {
            return Err("mvfg missing history copies".to_owned());
        };
        let show_b = !history.valid || f.reset;
        let mut flags = switches();
        if f.depth_inverted {
            flags |= F_DEPTH_INVERTED;
        }
        if read_format(f.format) == DXGI_FORMAT_R16G16B16A16_FLOAT {
            flags |= F_HDR;
        }
        if show_b {
            flags |= F_SHOW_B;
        }
        let a_render = if history.valid {
            history.render
        } else {
            f.render
        };
        let a_scale = if history.valid {
            history.vectors_scale
        } else {
            f.vectors_scale
        };
        let base = Constants {
            rsz: [f.render[0].max(1), f.render[1].max(1)],
            rsz_a: [a_render[0].max(1), a_render[1].max(1)],
            osz: f.size,
            vscale: f.vectors_scale,
            vscale_a: a_scale,
            t: 0.5,
            level: 0,
            flags,
            near: f.planes[0],
            far: f.planes[1],
            pad: 0,
        };

        let first = shared.next.fetch_add(count as u32, Relaxed);
        let srv = |resource: &ID3D12Resource,
                   format: DXGI_FORMAT,
                   at: D3D12_CPU_DESCRIPTOR_HANDLE| {
            let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: read_format(format),
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_SRV {
                        MostDetailedMip: 0,
                        MipLevels: 1,
                        ..Default::default()
                    },
                },
            };
            // SAFETY: live resource and descriptor slot in MVFG heap.
            unsafe { device.CreateShaderResourceView(resource, Some(&desc), at) };
        };
        let uav_tex = |resource: &ID3D12Resource,
                       format: DXGI_FORMAT,
                       at: D3D12_CPU_DESCRIPTOR_HANDLE| {
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_UAV {
                        MipSlice: 0,
                        PlaneSlice: 0,
                    },
                },
            };
            // SAFETY: live resource and descriptor slot in MVFG heap.
            unsafe {
                device.CreateUnorderedAccessView(
                    resource,
                    None::<&ID3D12Resource>,
                    Some(&desc),
                    at,
                )
            };
        };
        let format_of = |r: &ID3D12Resource| {
            // SAFETY: live resource.
            unsafe { r.GetDesc() }.Format
        };
        let mut tables = Vec::with_capacity(count);
        for k in 0..count {
            let slot = ((first + k as u32) % TABLES) * TABLE;
            let cpu = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: shared.cpu + ((slot + at) * shared.step) as usize,
            };
            srv(&history.picture, f.format, cpu(0));
            srv(f.picture, f.format, cpu(1));
            srv(f.depth, format_of(f.depth), cpu(2));
            srv(f.vectors, format_of(f.vectors), cpu(3));
            srv(&depth_a, format_of(&depth_a), cpu(4));
            srv(&vectors_a, format_of(&vectors_a), cpu(5));
            uav_tex(&self.dilated, DXGI_FORMAT_R16G16B16A16_FLOAT, cpu(6));
            let keys = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R32_UINT,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_UAV {
                        FirstElement: 0,
                        NumElements: self.render[0].max(1) * self.render[1].max(1),
                        ..Default::default()
                    },
                },
            };
            // SAFETY: live buffer and descriptor slot in MVFG heap.
            unsafe {
                device.CreateUnorderedAccessView(
                    &self.keys,
                    None::<&ID3D12Resource>,
                    Some(&keys),
                    cpu(7),
                )
            };
            for (l, level) in self.levels.iter().enumerate() {
                uav_tex(level, DXGI_FORMAT_R16G16B16A16_FLOAT, cpu(8 + l as u32));
            }
            uav_tex(&f.outputs[k], write_format(f.format), cpu(15));
            tables.push(D3D12_GPU_DESCRIPTOR_HANDLE {
                ptr: shared.gpu + u64::from(slot * shared.step),
            });
        }

        let groups = |s: [u32; 2]| (s[0].div_ceil(8), s[1].div_ceil(8));
        let all_uav = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                    pResource: std::mem::ManuallyDrop::new(None),
                }),
            },
        };
        // SAFETY: `list` is open, resources and descriptor heap remain live through GPU execution.
        unsafe {
            let dispatch = |pass: usize,
                            table: D3D12_GPU_DESCRIPTOR_HANDLE,
                            c: &Constants,
                            size: [u32; 2]| {
                list.SetPipelineState(&shared.pipelines[pass]);
                list.SetComputeRoot32BitConstants(
                    0,
                    CONSTANTS,
                    (c as *const Constants).cast(),
                    0,
                );
                list.SetComputeRootDescriptorTable(1, table);
                let (x, y) = groups(size);
                list.Dispatch(x, y, 1);
                list.ResourceBarrier(std::slice::from_ref(&all_uav));
            };
            list.SetDescriptorHeaps(&[Some(shared.views.clone())]);
            list.SetComputeRootSignature(&shared.root);
            if !show_b {
                dispatch(PREP, tables[0], &base, f.render);
            }
            for (k, &table) in tables.iter().enumerate() {
                let mut c = base;
                c.t = (k + 1) as f32 / (count + 1) as f32;
                if !show_b {
                    dispatch(CLEAR, table, &c, f.render);
                    dispatch(KEYS, table, &c, f.render);
                    dispatch(SCATTER, table, &c, f.render);
                    for l in 0..LEVELS {
                        c.level = l as u32;
                        dispatch(DOWN, table, &c, self.level_size[l + 1]);
                    }
                    for l in (0..LEVELS).rev() {
                        c.level = l as u32;
                        dispatch(UP, table, &c, self.level_size[l]);
                    }
                    c.level = 0;
                }
                dispatch(RESOLVE, table, &c, f.size);
            }
            let copy = |from: &ID3D12Resource, to: &ID3D12Resource| {
                list.ResourceBarrier(&[
                    transition(
                        from,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                    ),
                    transition(to, HISTORY_REST, D3D12_RESOURCE_STATE_COPY_DEST),
                ]);
                list.CopyResource(to, from);
                list.ResourceBarrier(&[
                    transition(
                        from,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                    ),
                    transition(to, D3D12_RESOURCE_STATE_COPY_DEST, HISTORY_REST),
                ]);
            };
            copy(f.picture, &history.picture);
            copy(f.depth, &depth_a);
            copy(f.vectors, &vectors_a);
        }
        history.render = f.render;
        history.vectors_scale = f.vectors_scale;
        history.valid = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mvfg_env_parses_multipliers_cleanly() {
        assert_eq!(parse_mvfg_env(None), 0);
        assert_eq!(parse_mvfg_env(Some("")), 0);
        assert_eq!(parse_mvfg_env(Some("off")), 0);
        assert_eq!(parse_mvfg_env(Some("0")), 0);
        assert_eq!(parse_mvfg_env(Some("1x")), 0);
        assert_eq!(parse_mvfg_env(Some("1")), 1);
        assert_eq!(parse_mvfg_env(Some("2x")), 1);
        assert_eq!(parse_mvfg_env(Some("3x")), 2);
        assert_eq!(parse_mvfg_env(Some("4")), 3);
        assert_eq!(parse_mvfg_env(Some("6x")), MOST);
        assert_eq!(parse_mvfg_env(Some("99x")), MOST);
        assert_eq!(parse_mvfg_env(Some("bad")), 0);
    }

    #[test]
    fn mvfg_switches_parse_flags() {
        assert_eq!(parse_switches(None), 0);
        assert_eq!(parse_switches(Some("nogap,mvflip")), 8 | 256);
        assert_eq!(parse_switches(Some("nofringe")), 0x8000_0000);
    }

    #[test]
    fn format_helpers_strip_srgb_and_typeless_for_compute() {
        assert_eq!(
            read_format(DXGI_FORMAT_D32_FLOAT),
            DXGI_FORMAT_R32_FLOAT
        );
        assert_eq!(
            read_format(DXGI_FORMAT_R8G8B8A8_TYPELESS),
            DXGI_FORMAT_R8G8B8A8_UNORM
        );
        assert_eq!(
            write_format(DXGI_FORMAT_R8G8B8A8_UNORM_SRGB),
            DXGI_FORMAT_R8G8B8A8_UNORM
        );
        assert_eq!(
            write_format(DXGI_FORMAT_B8G8R8A8_UNORM_SRGB),
            DXGI_FORMAT_B8G8R8A8_UNORM
        );
    }
}
