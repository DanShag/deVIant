//! AMD FidelityFX host runtime wrapper (`amd_fidelityfx_loader_dx12.dll`).
//!
//! Adapted from `skuza/vodka` / `cicicitroen/pascal-gtx10` / `larpcity/larp`
//! (`larp-gpu/src/ffx.rs`, GPL-3.0-or-later).
//!
//! Loads AMD's PC FidelityFX loader dynamically from `VICTORY_FSR_PATH` when
//! configured by the user; no proprietary AMD DLLs are linked into or shipped
//! with this workspace. All structs mirror AMD's public FidelityFX API headers
//! (`ffx_api.h`, `dx12/ffx_api_dx12.h`, `ffx_upscale.h`).

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::core::Interface;

/// `ffxReturnCode_t` values (`FfxApiReturnCodes`).
pub const OK: u32 = 0;
pub const ERROR: u32 = 1;
pub const UNKNOWN_DESCTYPE: u32 = 2;
pub const PARAMETER: u32 = 6;

/// Description types (`ffx_api.h`, `ffx_api_dx12.h`, `ffx_upscale.h`).
pub const QUERY_GET_VERSIONS: u64 = 4;
pub const QUERY_GET_PROVIDER_VERSION: u64 = 6;
pub const CREATE_BACKEND_DX12: u64 = 0x0000_0002;
pub const CREATE_UPSCALE: u64 = 0x0001_0000;
pub const DISPATCH_UPSCALE: u64 = 0x0001_0001;
pub const QUERY_UPSCALE_JITTER_PHASE_COUNT: u64 = 0x0001_0004;
pub const QUERY_UPSCALE_JITTER_OFFSET: u64 = 0x0001_0005;
pub const QUERY_UPSCALE_GPU_MEMORY: u64 = 0x0001_0008;
pub const CREATE_UPSCALE_VERSION: u64 = 0x0001_000B;
pub const CREATE_FRAMEGENERATION: u64 = 0x0002_0001;

/// `FfxApiResourceState` bits used across upscaler dispatch.
pub const STATE_UNORDERED_ACCESS: u32 = 1 << 1;
pub const STATE_COMPUTE_READ: u32 = 1 << 2;

/// `FfxApiResourceDescription`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ResourceDescription {
    pub kind: u32,
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub mip_count: u32,
    pub flags: u32,
    pub usage: u32,
}

/// `FfxApiResource`: a resource passed to the FidelityFX runtime.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Resource {
    pub resource: *mut c_void,
    pub description: ResourceDescription,
    pub state: u32,
}

impl Resource {
    pub const NONE: Resource = Resource {
        resource: std::ptr::null_mut(),
        description: ResourceDescription {
            kind: 0,
            format: 0,
            width: 0,
            height: 0,
            depth: 0,
            mip_count: 0,
            flags: 0,
            usage: 0,
        },
        state: 0,
    };
}

const _: () = assert!(std::mem::size_of::<Resource>() == 0x30);

/// `ffxApiGetSurfaceFormatDX12`: maps DXGI formats to FidelityFX surface format codes.
pub fn surface_format(format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT) -> u32 {
    use windows::Win32::Graphics::Dxgi::Common::*;
    match format {
        DXGI_FORMAT_R32G32B32A32_TYPELESS => 1,
        DXGI_FORMAT_R32G32B32A32_UINT => 2,
        DXGI_FORMAT_R32G32B32A32_FLOAT => 3,
        DXGI_FORMAT_R16G16B16A16_FLOAT => 4,
        DXGI_FORMAT_R32G32_FLOAT => 6,
        DXGI_FORMAT_X32_TYPELESS_G8X24_UINT
        | DXGI_FORMAT_X24_TYPELESS_G8_UINT
        | DXGI_FORMAT_R8_UINT => 7,
        DXGI_FORMAT_R24G8_TYPELESS
        | DXGI_FORMAT_D24_UNORM_S8_UINT
        | DXGI_FORMAT_R24_UNORM_X8_TYPELESS
        | DXGI_FORMAT_R32_UINT => 8,
        DXGI_FORMAT_R8G8B8A8_TYPELESS => 9,
        DXGI_FORMAT_R8G8B8A8_UNORM => 10,
        DXGI_FORMAT_R8G8B8A8_SNORM => 11,
        DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => 12,
        DXGI_FORMAT_B8G8R8A8_TYPELESS => 13,
        DXGI_FORMAT_B8G8R8A8_UNORM => 14,
        DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => 15,
        DXGI_FORMAT_R11G11B10_FLOAT => 16,
        DXGI_FORMAT_R10G10B10A2_UNORM => 17,
        DXGI_FORMAT_R16G16_FLOAT => 18,
        DXGI_FORMAT_R16G16_UINT => 19,
        DXGI_FORMAT_R16_FLOAT => 21,
        DXGI_FORMAT_R16_UINT => 22,
        DXGI_FORMAT_D16_UNORM | DXGI_FORMAT_R16_UNORM => 23,
        DXGI_FORMAT_R16_SNORM => 24,
        DXGI_FORMAT_R8_UNORM | DXGI_FORMAT_A8_UNORM => 25,
        DXGI_FORMAT_R8G8_UNORM => 26,
        DXGI_FORMAT_R8G8_UINT => 27,
        DXGI_FORMAT_R32G8X24_TYPELESS
        | DXGI_FORMAT_D32_FLOAT_S8X24_UINT
        | DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS
        | DXGI_FORMAT_D32_FLOAT
        | DXGI_FORMAT_R32_FLOAT => 28,
        DXGI_FORMAT_R9G9B9E5_SHAREDEXP => 29,
        DXGI_FORMAT_R16G16B16A16_TYPELESS => 30,
        DXGI_FORMAT_R32G32_TYPELESS => 31,
        DXGI_FORMAT_R10G10B10A2_TYPELESS => 32,
        DXGI_FORMAT_R16G16_TYPELESS => 33,
        DXGI_FORMAT_R16_TYPELESS => 34,
        DXGI_FORMAT_R8_TYPELESS => 35,
        DXGI_FORMAT_R8G8_TYPELESS => 36,
        DXGI_FORMAT_R32_TYPELESS => 37,
        DXGI_FORMAT_R8_SNORM => 39,
        _ => 0,
    }
}

/// Builds an [`Resource`] descriptor for a host `ID3D12Resource` in `state`.
pub fn resource(
    texture: &ID3D12Resource,
    state: u32,
) -> Resource {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_RESOURCE_DIMENSION_TEXTURE1D, D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        D3D12_RESOURCE_DIMENSION_TEXTURE3D, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    };
    use windows::Win32::Graphics::Dxgi::Common::*;
    // SAFETY: `texture` is a live `ID3D12Resource`.
    let desc = unsafe { texture.GetDesc() };
    const DEPTH_TARGET: u32 = 1 << 2;
    const STENCIL_TARGET: u32 = 1 << 5;
    const UAV: u32 = 1 << 1;
    let mut usage = match desc.Format {
        DXGI_FORMAT_D16_UNORM | DXGI_FORMAT_D32_FLOAT => DEPTH_TARGET,
        DXGI_FORMAT_D24_UNORM_S8_UINT | DXGI_FORMAT_D32_FLOAT_S8X24_UINT => {
            DEPTH_TARGET | STENCIL_TARGET
        }
        _ => 0,
    };
    if desc.Flags.contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS) {
        usage |= UAV;
    }
    let kind = match (desc.Dimension, desc.DepthOrArraySize) {
        (D3D12_RESOURCE_DIMENSION_TEXTURE1D, _) => 1,
        (D3D12_RESOURCE_DIMENSION_TEXTURE2D, 6) => 3,
        (D3D12_RESOURCE_DIMENSION_TEXTURE2D, _) => 2,
        (D3D12_RESOURCE_DIMENSION_TEXTURE3D, _) => 4,
        _ => 0,
    };
    Resource {
        resource: texture.as_raw(),
        description: ResourceDescription {
            kind,
            format: surface_format(desc.Format),
            width: desc.Width as u32,
            height: desc.Height,
            depth: u32::from(desc.DepthOrArraySize),
            mip_count: u32::from(desc.MipLevels),
            flags: 0,
            usage,
        },
        state,
    }
}

/// `ffxApiHeader`: common header chained in all FidelityFX API structs.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Header {
    pub kind: u64,
    pub next: *mut Header,
}

impl Header {
    pub const fn new(kind: u64) -> Self {
        Self {
            kind,
            next: std::ptr::null_mut(),
        }
    }
}

/// `ffxCreateBackendDX12Desc`: host D3D12 device passed at context creation.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct BackendDx12 {
    pub header: Header,
    pub device: *mut c_void,
}

#[repr(C)]
struct GetVersions {
    header: Header,
    create_desc_type: u64,
    device: *mut c_void,
    count: *mut u64,
    ids: *mut u64,
    names: *mut *const u8,
}

#[repr(C)]
pub struct ProviderVersion {
    pub header: Header,
    pub id: u64,
    pub name: *const u8,
}

pub type Context = *mut c_void;
type Create = unsafe extern "C" fn(*mut Context, *mut Header, *const c_void) -> u32;
type Destroy = unsafe extern "C" fn(*mut Context, *const c_void) -> u32;
type Configure = unsafe extern "C" fn(*mut Context, *const Header) -> u32;
type Query = unsafe extern "C" fn(*mut Context, *mut Header) -> u32;
type Dispatch = unsafe extern "C" fn(*mut Context, *const Header) -> u32;

/// Entry points loaded from `amd_fidelityfx_loader_dx12.dll`.
pub struct Api {
    pub create: Create,
    pub destroy: Destroy,
    pub _configure: Configure,
    pub query: Query,
    pub dispatch: Dispatch,
}

static API: OnceLock<Api> = OnceLock::new();

pub fn api() -> Option<&'static Api> {
    API.get()
}

pub fn backend() -> Option<BackendDx12> {
    let host = crate::host::host()?;
    Some(BackendDx12 {
        header: Header::new(CREATE_BACKEND_DX12),
        device: host.device.as_raw(),
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn export(module: usize, name: &std::ffi::CStr) -> Result<usize, String> {
    use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
    // SAFETY: `module` is a live loaded HMODULE and `name` is NUL-terminated.
    match unsafe { GetProcAddress(module as _, name.as_ptr().cast()) } {
        Some(f) => Ok(f as usize),
        None => Err(format!(
            "the FidelityFX loader has no {}",
            name.to_string_lossy()
        )),
    }
}

/// Resolves `amd_fidelityfx_loader_dx12.dll` inside `VICTORY_FSR_PATH` if
/// configured and present on disk.
pub fn requested_loader_path() -> Option<PathBuf> {
    let folder = std::env::var("VICTORY_FSR_PATH")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())?;
    let path = PathBuf::from(folder).join("amd_fidelityfx_loader_dx12.dll");
    if path.is_file() {
        Some(path)
    } else {
        static WARNED: AtomicBool = AtomicBool::new(false);
        if !WARNED.swap(true, Relaxed) {
            tracing::warn!(
                path = %path.display(),
                "VICTORY_FSR_PATH is set, but amd_fidelityfx_loader_dx12.dll was not found"
            );
        }
        None
    }
}

/// Lists versions offered by the PC FidelityFX runtime for `create_desc_type`.
pub fn versions(create_desc_type: u64) -> Vec<(u64, String)> {
    let (Some(api), Some(host)) = (api(), crate::host::host()) else {
        return Vec::new();
    };
    let mut count = 0u64;
    let mut q = GetVersions {
        header: Header::new(QUERY_GET_VERSIONS),
        create_desc_type,
        device: host.device.as_raw(),
        count: &mut count,
        ids: std::ptr::null_mut(),
        names: std::ptr::null_mut(),
    };
    // SAFETY: valid query header with null context writes `count`.
    if unsafe { (api.query)(std::ptr::null_mut(), &mut q.header) } != OK || count == 0 {
        return Vec::new();
    }
    let mut ids = vec![0u64; count as usize];
    let mut names = vec![std::ptr::null::<u8>(); count as usize];
    q.ids = ids.as_mut_ptr();
    q.names = names.as_mut_ptr();
    // SAFETY: `ids` and `names` have length `count` as returned above.
    if unsafe { (api.query)(std::ptr::null_mut(), &mut q.header) } != OK {
        return Vec::new();
    }
    ids.iter()
        .zip(&names)
        .take(count as usize)
        .map(|(&id, &name)| {
            let text = if name.is_null() {
                String::from("?")
            } else {
                // SAFETY: static NUL-terminated string owned by the FidelityFX runtime.
                unsafe { std::ffi::CStr::from_ptr(name.cast()) }
                    .to_string_lossy()
                    .into_owned()
            };
            (id, text)
        })
        .collect()
}

/// Queries the active provider version name for a created FidelityFX context.
pub fn provider(context: &mut Context) -> Option<String> {
    let api = api()?;
    let mut q = ProviderVersion {
        header: Header::new(QUERY_GET_PROVIDER_VERSION),
        id: 0,
        name: std::ptr::null(),
    };
    // SAFETY: `context` was created by `(api.create)` and is valid.
    if unsafe { (api.query)(context, &mut q.header) } != OK || q.name.is_null() {
        return None;
    }
    // SAFETY: static NUL-terminated string owned by the FidelityFX runtime.
    Some(
        unsafe { std::ffi::CStr::from_ptr(q.name.cast()) }
            .to_string_lossy()
            .into_owned(),
    )
}

/// Loads `amd_fidelityfx_loader_dx12.dll` from `VICTORY_FSR_PATH` once the host
/// D3D12 device is available.
pub fn prepare() -> Result<String, String> {
    static ANSWER: OnceLock<Result<String, String>> = OnceLock::new();
    ANSWER.get_or_init(load).clone()
}

fn load() -> Result<String, String> {
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
    };
    crate::host::host().ok_or_else(|| "no host D3D12 device".to_owned())?;
    let path = requested_loader_path()
        .ok_or_else(|| "VICTORY_FSR_PATH is unset or missing amd_fidelityfx_loader_dx12.dll".to_owned())?;
    let path_str = path.to_string_lossy();
    let w = wide(&path_str);
    // SAFETY: `w` is NUL-terminated; altered search path loads sibling effect DLLs.
    let module = unsafe {
        LoadLibraryExW(
            w.as_ptr(),
            std::ptr::null_mut(),
            LOAD_WITH_ALTERED_SEARCH_PATH,
        )
    };
    if module.is_null() {
        return Err(format!("LoadLibraryExW failed for {path_str}"));
    }
    let module = module as usize;
    let (create, destroy, configure, query, dispatch) = (
        export(module, c"ffxCreateContext")?,
        export(module, c"ffxDestroyContext")?,
        export(module, c"ffxConfigure")?,
        export(module, c"ffxQuery")?,
        export(module, c"ffxDispatch")?,
    );
    // SAFETY: signatures match `ffx_api.h` exports resolved from `amd_fidelityfx_loader_dx12.dll`.
    let api = unsafe {
        Api {
            create: std::mem::transmute::<usize, Create>(create),
            destroy: std::mem::transmute::<usize, Destroy>(destroy),
            _configure: std::mem::transmute::<usize, Configure>(configure),
            query: std::mem::transmute::<usize, Query>(query),
            dispatch: std::mem::transmute::<usize, Dispatch>(dispatch),
        }
    };
    let _ = API.set(api);
    let names = |kind| {
        let v: Vec<String> = versions(kind).into_iter().map(|(_, name)| name).collect();
        if v.is_empty() {
            "none".to_owned()
        } else {
            v.join(", ")
        }
    };
    let upscaler = names(CREATE_UPSCALE);
    let framegeneration = names(CREATE_FRAMEGENERATION);
    Ok(format!(
        "FidelityFX loader {path_str}; upscaler versions: {upscaler}; frame generation versions: {framegeneration}"
    ))
}

#[cfg(test)]
mod tests {
    use super::surface_format;
    use windows::Win32::Graphics::Dxgi::Common::*;

    #[test]
    fn surface_format_maps_common_upscaler_formats() {
        assert_eq!(surface_format(DXGI_FORMAT_R16G16B16A16_FLOAT), 4);
        assert_eq!(surface_format(DXGI_FORMAT_R11G11B10_FLOAT), 16);
        assert_eq!(surface_format(DXGI_FORMAT_R16G16_FLOAT), 18);
        assert_eq!(surface_format(DXGI_FORMAT_D32_FLOAT), 28);
        assert_eq!(surface_format(DXGI_FORMAT_R8_UNORM), 25);
        assert_eq!(surface_format(DXGI_FORMAT_UNKNOWN), 0);
    }
}
