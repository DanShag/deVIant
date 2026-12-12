//! Official AMD FidelityFX FSR 3.1 upscaler via `amd_fidelityfx_loader_dx12.dll`.
//!
//! Adapted from `skuza/vodka` / `cicicitroen/pascal-gtx10` / `larpcity/larp`
//! (`larp-gpu/src/{fsr.rs,dlss.rs}`, GPL-3.0-or-later).
//!
//! When `VICTORY_FSR_PATH` points to AMD's PC FidelityFX runtime folder, the
//! four FidelityFX exports imported by the title from
//! `amd_fidelityfx_loader_xbox.dll` (`ffxCreateContext`, `ffxDestroyContext`,
//! `ffxQuery`, `ffxDispatch`) are intercepted here and routed directly to the
//! host D3D12 FidelityFX runtime instead of the console software fallback.
//! When `VICTORY_FSR_PATH` is unset, the interception stays inactive.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::core::Interface;

use crate::ffx::{self, Header};
use crate::object::This;

/// `ffxCreateContextDescUpscale`.
#[repr(C)]
#[derive(Clone, Copy)]
struct CreateUpscale {
    header: Header,
    flags: u32,
    max_render: [u32; 2],
    max_upscale: [u32; 2],
    message: Option<Message>,
}

/// `ffxCreateContextDescUpscaleVersion`.
#[repr(C)]
struct UpscaleVersion {
    header: Header,
    version: u32,
}

type Message = unsafe extern "C" fn(kind: u32, text: *const u16);

/// `ffxDispatchDescUpscale` (booleans stored as single bytes, matching the C ABI).
#[repr(C)]
#[derive(Clone, Copy)]
struct DispatchUpscale {
    header: Header,
    command_list: *mut c_void,
    /// Color, depth, motion vectors, exposure, reactive, transparency & composition, output.
    resources: [ffx::Resource; 7],
    jitter: [f32; 2],
    vectors_scale: [f32; 2],
    render: [u32; 2],
    upscale: [u32; 2],
    sharpen: u8,
    sharpness: f32,
    frame_ms: f32,
    pre_exposure: f32,
    reset: u8,
    planes: [f32; 2],
    fov: f32,
    meters: f32,
    flags: u32,
}

const _: () = {
    assert!(std::mem::size_of::<ffx::Resource>() == 0x30);
    assert!(std::mem::size_of::<CreateUpscale>() == 0x30);
    assert!(std::mem::offset_of!(DispatchUpscale, jitter) == 0x168);
    assert!(std::mem::offset_of!(DispatchUpscale, sharpness) == 0x18C);
    assert!(std::mem::offset_of!(DispatchUpscale, reset) == 0x198);
    assert!(std::mem::size_of::<DispatchUpscale>() == 0x1B0);
};

const OUTPUT: usize = 6;
/// Required upscaler slots: color (0), depth (1), motion vectors (2), output (6).
const REQUIRED: [usize; 4] = [0, 1, 2, OUTPUT];
const D3D12_STATE_UNORDERED_ACCESS: u32 = 0x8;
const D3D12_STATE_NON_PIXEL_SHADER_RESOURCE: u32 = 0x40;

static PREPARED: OnceLock<Result<String, String>> = OnceLock::new();

/// Whether `VICTORY_FSR_PATH` is set and points to `amd_fidelityfx_loader_dx12.dll`.
pub fn requested() -> bool {
    loader_path().is_some()
}

/// Returns the resolved `amd_fidelityfx_loader_dx12.dll` path when configured.
pub fn loader_path() -> Option<PathBuf> {
    ffx::requested_loader_path()
}

/// Loads `amd_fidelityfx_loader_dx12.dll` and checks that an upscaler provider
/// is available on the host device.
pub fn prepare() -> Result<String, String> {
    PREPARED
        .get_or_init(|| {
            let line = ffx::prepare()?;
            if ffx::versions(ffx::CREATE_UPSCALE).is_empty() {
                return Err(format!(
                    "the FidelityFX runtime offers no upscaler on this device ({line})"
                ));
            }
            Ok(line)
        })
        .clone()
}

fn parse_sharpness(raw: Option<&str>) -> f32 {
    raw.and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map_or(0.0, |v| v.clamp(0.0, 1.0))
}

fn sharpness() -> f32 {
    static SHARP: OnceLock<f32> = OnceLock::new();
    *SHARP.get_or_init(|| parse_sharpness(std::env::var("VICTORY_FSR_SHARP").ok().as_deref()))
}

struct Runtime {
    context: Mutex<ffx::Context>,
}

// SAFETY: `ffx::Context` is an opaque runtime handle synchronized by `Mutex`.
unsafe impl Send for Runtime {}
// SAFETY: synchronized by `Mutex`.
unsafe impl Sync for Runtime {}

impl Drop for Runtime {
    fn drop(&mut self) {
        let Some(api) = ffx::api() else {
            return;
        };
        let context = self.context.get_mut().unwrap_or_else(|e| e.into_inner());
        // SAFETY: `context` is valid and all command lists holding it have completed.
        let result = unsafe { (api.destroy)(context, std::ptr::null()) };
        if result != ffx::OK {
            tracing::warn!(result, "FSR: a context could not be destroyed");
        }
        DESTROYED.fetch_add(1, Relaxed);
    }
}

struct Context {
    flags: u32,
    runtime: Option<Arc<Runtime>>,
}

static CREATED: AtomicU64 = AtomicU64::new(0);
static DESTROYED: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);
static EVALUATED: AtomicU64 = AtomicU64::new(0);
static FAILED: AtomicU64 = AtomicU64::new(0);
static SKIPPED: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" fn message(kind: u32, text: *const u16) {
    static SAID: AtomicU64 = AtomicU64::new(0);
    if text.is_null() || SAID.fetch_add(1, Relaxed) >= 50 {
        return;
    }
    let mut len = 0usize;
    // SAFETY: `text` is NUL-terminated for the duration of the callback.
    while unsafe { text.add(len).read() } != 0 {
        len += 1;
    }
    // SAFETY: `len` UTF-16 units measured above.
    let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
    let level = if kind == 0 { "error" } else { "warning" };
    tracing::warn!(kind = level, "FSR: the runtime says: {}", text.trim_end());
}

fn header_type(desc: *const u8) -> u64 {
    // SAFETY: every FidelityFX descriptor begins with `ffxApiHeader`.
    unsafe { desc.cast::<Header>().read_unaligned() }.kind
}

fn read_unaligned<T: Copy>(desc: *const u8, offset: usize) -> T {
    // SAFETY: caller verified the descriptor kind and fixed FidelityFX struct layout.
    unsafe { desc.add(offset).cast::<T>().read_unaligned() }
}

fn title_version(desc: *const u8) -> Option<u32> {
    // SAFETY: `desc` begins with `Header`.
    let mut next = unsafe { desc.cast::<Header>().read_unaligned() }.next;
    for _ in 0..8 {
        if next.is_null() {
            return None;
        }
        // SAFETY: element in the caller's linked `ffxApiHeader` chain.
        let header = unsafe { next.read_unaligned() };
        if header.kind == ffx::CREATE_UPSCALE_VERSION {
            // SAFETY: `header.kind` identifies `UpscaleVersion`.
            return Some(unsafe { next.cast::<UpscaleVersion>().read_unaligned() }.version);
        }
        next = header.next;
    }
    None
}

fn create_inner(desc: *const u8) -> (Context, u32) {
    // SAFETY: caller verified non-null `desc` with `CREATE_UPSCALE` header.
    let title = unsafe { desc.cast::<CreateUpscale>().read_unaligned() };
    let refused = |why: &str, result: u32| {
        REFUSED.fetch_add(1, Relaxed);
        tracing::error!(
            result,
            "FSR: the title's upscaler context was not made: {why}; its dispatches record nothing"
        );
        (
            Context {
                flags: title.flags,
                runtime: None,
            },
            if result == ffx::OK { ffx::ERROR } else { result },
        )
    };
    match prepare() {
        Ok(line) => {
            static LOGGED_PREPARE: AtomicBool = AtomicBool::new(false);
            if !LOGGED_PREPARE.swap(true, Relaxed) {
                tracing::info!("{line}");
            }
        }
        Err(why) => return refused(&why, ffx::ERROR),
    }
    let Some(api) = ffx::api() else {
        return refused("no FidelityFX runtime", ffx::ERROR);
    };
    let Some(mut backend) = ffx::backend() else {
        return refused("no host device", ffx::ERROR);
    };
    let version = title_version(desc);
    let mut version_desc = UpscaleVersion {
        header: Header::new(ffx::CREATE_UPSCALE_VERSION),
        version: version.unwrap_or(0),
    };
    if version.is_some() {
        backend.header.next = &mut version_desc.header;
    }
    let mut create = CreateUpscale {
        header: Header {
            kind: ffx::CREATE_UPSCALE,
            next: &mut backend.header,
        },
        flags: title.flags,
        max_render: title.max_render,
        max_upscale: title.max_upscale,
        message: Some(message as Message),
    };
    let mut context: ffx::Context = std::ptr::null_mut();
    if let Some(host) = crate::host::host() {
        host.log_video_memory("right before the FSR context is made");
    }
    // SAFETY: valid chain backed by stack structs alive across the call.
    let result = unsafe { (api.create)(&mut context, &mut create.header, std::ptr::null()) };
    if let Some(host) = crate::host::host() {
        host.log_video_memory("right after the FSR context is made");
    }
    if result != ffx::OK || context.is_null() {
        return refused("the runtime refused it", result);
    }
    CREATED.fetch_add(1, Relaxed);
    let running = ffx::provider(&mut context);
    tracing::info!(
        flags = format_args!("{:#x}", title.flags),
        max_render = format_args!("{}x{}", title.max_render[0], title.max_render[1]),
        max_upscale = format_args!("{}x{}", title.max_upscale[0], title.max_upscale[1]),
        headers = version.map_or_else(
            || "none".to_owned(),
            |v| format!("{}.{}.{}", v >> 22, (v >> 12) & 0x3FF, v & 0xFFF)
        ),
        runs = running.as_deref().unwrap_or("?"),
        sharpness = sharpness(),
        "FSR: the title's upscaler context made"
    );
    (
        Context {
            flags: title.flags,
            runtime: Some(Arc::new(Runtime {
                context: Mutex::new(context),
            })),
        },
        ffx::OK,
    )
}

/// Exported replacement for `amd_fidelityfx_loader_xbox.dll!ffxCreateContext`.
pub extern "system" fn create_context(
    context: *mut *mut c_void,
    desc: *const u8,
    _alloc: *const c_void,
) -> u32 {
    if context.is_null() || desc.is_null() {
        return ffx::PARAMETER;
    }
    let kind = header_type(desc);
    if kind != ffx::CREATE_UPSCALE {
        once_unknown("create", kind);
        return ffx::UNKNOWN_DESCTYPE;
    }
    let (ctx, code) = create_inner(desc);
    // Always write a valid Context handle even if creation failed, as the title
    // can assume a context pointer was written on return.
    // SAFETY: caller passed writable output pointer.
    unsafe { context.write(Box::into_raw(Box::new(ctx)).cast()) };
    code
}

/// Exported replacement for `amd_fidelityfx_loader_xbox.dll!ffxDestroyContext`.
pub extern "system" fn destroy_context(
    context: *mut *mut c_void,
    _alloc: *const c_void,
) -> u32 {
    if context.is_null() {
        return ffx::PARAMETER;
    }
    // SAFETY: `context` holds a pointer previously written by `create_context`.
    let raw = unsafe { context.read() };
    if raw.is_null() {
        return ffx::PARAMETER;
    }
    // SAFETY: reclaims ownership allocated via `Box::into_raw` in `create_context`.
    drop(unsafe { Box::from_raw(raw.cast::<Context>()) });
    // SAFETY: clear caller's slot after freeing.
    unsafe { context.write(std::ptr::null_mut()) };
    tracing::debug!("FSR: destroyed upscaler context");
    ffx::OK
}

fn halton(index: i32, base: i32) -> f32 {
    let (mut f, mut result) = (1.0f32, 0.0f32);
    let mut current = index;
    while current > 0 {
        f /= base as f32;
        result += f * (current % base) as f32;
        current = (current as f32 / base as f32).floor() as i32;
    }
    result
}

fn query_runtime(ctx: &Context, desc: *mut u8) -> Option<u32> {
    let runtime = ctx.runtime.as_ref()?;
    let api = ffx::api()?;
    let size = match header_type(desc) {
        ffx::QUERY_UPSCALE_JITTER_PHASE_COUNT => 0x20,
        ffx::QUERY_UPSCALE_JITTER_OFFSET => 0x28,
        ffx::QUERY_UPSCALE_GPU_MEMORY => 0x18,
        _ => return None,
    };
    let mut copy = [0u64; 5];
    // SAFETY: caller's query descriptor is at least `size` bytes long (`<= 40`).
    unsafe {
        std::ptr::copy_nonoverlapping(desc.cast_const(), copy.as_mut_ptr().cast::<u8>(), size);
    }
    copy[1] = 0;
    let mut context = runtime.context.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: locked runtime context and sanitized query struct copy.
    Some(unsafe { (api.query)(&mut *context, copy.as_mut_ptr().cast()) })
}

/// Exported replacement for `amd_fidelityfx_loader_xbox.dll!ffxQuery`.
pub extern "system" fn query(context: *mut *mut c_void, desc: *mut u8) -> u32 {
    if desc.is_null() {
        return ffx::PARAMETER;
    }
    // SAFETY: if `context` is non-null, it points to a title slot holding our `Context`.
    let raw = if context.is_null() {
        std::ptr::null_mut()
    } else {
        unsafe { context.read() }
    };
    if !raw.is_null() {
        // SAFETY: `raw` was produced by `create_context` and lives until `destroy_context`.
        let ctx = unsafe { &*raw.cast::<Context>() };
        if let Some(code) = query_runtime(ctx, desc) {
            return code;
        }
    }
    let desc = desc.cast_const();
    match header_type(desc) {
        ffx::QUERY_UPSCALE_JITTER_PHASE_COUNT => {
            let render: u32 = read_unaligned(desc, 0x10);
            let display: u32 = read_unaligned(desc, 0x14);
            let out: *mut i32 = read_unaligned(desc, 0x18);
            if render == 0 || out.is_null() {
                return ffx::PARAMETER;
            }
            let count = (8.0f32 * (display as f32 / render as f32).powf(2.0)) as i32;
            // SAFETY: caller provided out pointer for phase count.
            unsafe { out.write(count) };
            ffx::OK
        }
        ffx::QUERY_UPSCALE_JITTER_OFFSET => {
            let index: i32 = read_unaligned(desc, 0x10);
            let count: i32 = read_unaligned(desc, 0x14);
            let (x, y): (*mut f32, *mut f32) =
                (read_unaligned(desc, 0x18), read_unaligned(desc, 0x20));
            if count <= 0 || x.is_null() || y.is_null() {
                return ffx::PARAMETER;
            }
            let i = index.rem_euclid(count) + 1;
            // SAFETY: caller provided out pointers for X and Y jitter.
            unsafe {
                x.write(halton(i, 2) - 0.5);
                y.write(halton(i, 3) - 0.5);
            }
            ffx::OK
        }
        ffx::QUERY_UPSCALE_GPU_MEMORY => {
            let out: *mut u64 = read_unaligned(desc, 0x10);
            if out.is_null() {
                return ffx::PARAMETER;
            }
            // SAFETY: `FfxApiEffectMemoryUsage` has two `u64` fields (`total`, `aliasable`).
            unsafe {
                out.write_unaligned(0);
                out.add(1).write_unaligned(0);
            }
            ffx::OK
        }
        other => {
            once_unknown("query", other);
            ffx::UNKNOWN_DESCTYPE
        }
    }
}

fn once_unknown(call: &str, kind: u64) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::warn!(
            call,
            kind = format_args!("{kind:#x}"),
            "FSR: a FidelityFX description of an unknown kind was passed (said once)"
        );
    }
}

fn once_failed(what: &str, result: u32) {
    FAILED.fetch_add(1, Relaxed);
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::error!(
            what,
            result,
            "FSR: a call failed; the title's upscaled picture is not written (said once; counted)"
        );
    }
}

fn prepare_input<'a>(
    list: &crate::host::HostList,
    resource: This,
) -> Option<&'a ID3D12Resource> {
    if resource.is_null() {
        return None;
    }
    let aliased = crate::resource::alias_of(resource)
        .is_some_and(|source| crate::texture::alias(list, resource, source));
    if !aliased
        && let Some(t) = crate::resource::host_copy(resource)
        && t.flags() & 0x7 == 0
    {
        crate::texture::upload_from(list, resource, 0);
    }
    // Synchronize colour-twin compute writes back to depth before reading if needed.
    list.twin_use(resource, false, false);
    crate::list::ensure_state(list, resource, D3D12_STATE_NON_PIXEL_SHADER_RESOURCE);
    crate::resource::host_resource(resource)
}

fn prepare_output<'a>(
    list: &crate::host::HostList,
    resource: This,
) -> Option<&'a ID3D12Resource> {
    if resource.is_null() {
        return None;
    }
    list.texture_written(resource);
    if !list.twin_use(resource, true, true) {
        crate::list::ensure_state(list, resource, D3D12_STATE_UNORDERED_ACCESS);
    }
    crate::resource::host_resource(resource)
}

/// Exported replacement for `amd_fidelityfx_loader_xbox.dll!ffxDispatch`.
pub extern "system" fn dispatch(context: *mut *mut c_void, desc: *const u8) -> u32 {
    if context.is_null() || desc.is_null() {
        return ffx::PARAMETER;
    }
    // SAFETY: `context` holds a slot written by `create_context`.
    let raw = unsafe { context.read() };
    if raw.is_null() {
        return ffx::PARAMETER;
    }
    let kind = header_type(desc);
    if kind != ffx::DISPATCH_UPSCALE {
        once_unknown("dispatch", kind);
        return ffx::UNKNOWN_DESCTYPE;
    }
    // SAFETY: `raw` is alive until `destroy_context`.
    let ctx = unsafe { &*raw.cast::<Context>() };
    let Some(api) = ffx::api() else {
        return ffx::ERROR;
    };
    let Some(runtime) = ctx.runtime.clone() else {
        SKIPPED.fetch_add(1, Relaxed);
        return ffx::ERROR;
    };
    // SAFETY: caller verified `DISPATCH_UPSCALE` header.
    let title = unsafe { desc.cast::<DispatchUpscale>().read_unaligned() };
    let title_list = title.command_list as This;
    let mut code = ffx::ERROR;
    let mut ran = false;

    crate::list::with_state(title_list, |list, state| {
        ran = true;
        state.flush_mesh_batch(list);
        state.flush_ambient_particles(list);

        let named = title.resources.map(|r| r.resource as This);
        let host: [Option<&ID3D12Resource>; 7] = std::array::from_fn(|i| match i {
            OUTPUT => prepare_output(list, named[i]),
            _ => prepare_input(list, named[i]),
        });
        let missing: Vec<usize> = REQUIRED.into_iter().filter(|&i| host[i].is_none()).collect();
        if !missing.is_empty() {
            SKIPPED.fetch_add(1, Relaxed);
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(
                    ?missing,
                    "FSR: a dispatch recorded nothing; required resource has no host copy (color 0, depth 1, motion vectors 2, output 6)"
                );
            }
            return;
        }

        let mut d = title;
        d.header.next = std::ptr::null_mut();
        d.command_list = list.list.as_raw();
        for (i, resource) in d.resources.iter_mut().enumerate() {
            let stated = if i == OUTPUT {
                ffx::STATE_UNORDERED_ACCESS
            } else {
                ffx::STATE_COMPUTE_READ
            };
            *resource = match host[i] {
                Some(h) => ffx::resource(h, stated),
                None => ffx::Resource::NONE,
            };
        }
        let s = sharpness();
        d.sharpen = u8::from(s > 0.0);
        d.sharpness = s;

        let result = {
            let mut guard = runtime.context.lock().unwrap_or_else(|e| e.into_inner());
            // SAFETY: open host command list, live D3D12 resources in declared states, locked context.
            unsafe { (api.dispatch)(&mut *guard, &d.header) }
        };
        list.mark_uav_dirty();
        if result == ffx::OK
            && let (Some(depth), Some(vectors)) = (host[1], host[2])
        {
            const DEPTH_INVERTED: u32 = 1 << 3;
            crate::mvfg::capture_inputs(
                list,
                depth,
                vectors,
                title.render,
                title.vectors_scale,
                title.planes,
                ctx.flags & DEPTH_INVERTED != 0,
                title.reset != 0,
            );
        }
        state.after_foreign(list);
        list.hold(Box::new(runtime.clone()));
        if result != ffx::OK {
            once_failed("dispatching", result);
            return;
        }
        EVALUATED.fetch_add(1, Relaxed);
        code = ffx::OK;
    });

    if !ran {
        SKIPPED.fetch_add(1, Relaxed);
    }
    code
}

/// Periodic FSR upscaler summary for diagnostics runs.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) -> Option<String> {
    if !requested() {
        return None;
    }
    let per = |v: &AtomicU64| v.swap(0, Relaxed) as f64 / frames.max(1.0);
    Some(format!(
        "FSR {:.2} dispatched/frame, {:.2} failed, {:.2} skipped; {} contexts made, {} destroyed, {} refused",
        per(&EVALUATED),
        per(&FAILED),
        per(&SKIPPED),
        CREATED.load(Relaxed),
        DESTROYED.load(Relaxed),
        REFUSED.load(Relaxed),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[repr(C)]
    struct PhaseQuery {
        header: Header,
        render_width: u32,
        display_width: u32,
        out: *mut i32,
    }

    #[repr(C)]
    struct JitterQuery {
        header: Header,
        index: i32,
        count: i32,
        out_x: *mut f32,
        out_y: *mut f32,
    }

    #[repr(C)]
    struct MemoryQuery {
        header: Header,
        out: *mut u64,
    }

    #[test]
    fn sharpness_env_parsing_clamps_and_rejects_bad_values() {
        assert_eq!(parse_sharpness(None), 0.0);
        assert_eq!(parse_sharpness(Some("")), 0.0);
        assert_eq!(parse_sharpness(Some("nan")), 0.0);
        assert_eq!(parse_sharpness(Some("-0.5")), 0.0);
        assert_eq!(parse_sharpness(Some(" 0.35 ")), 0.35);
        assert_eq!(parse_sharpness(Some("2.0")), 1.0);
    }

    #[test]
    fn halton_sequence_matches_fsr_reference() {
        assert!((halton(1, 2) - 0.5).abs() < 1e-6);
        assert!((halton(2, 2) - 0.25).abs() < 1e-6);
        assert!((halton(3, 2) - 0.75).abs() < 1e-6);
        assert!((halton(1, 3) - (1.0 / 3.0)).abs() < 1e-6);
    }

    #[test]
    fn query_fallback_answers_phase_jitter_and_memory() {
        let mut phase_count = 0i32;
        let mut pq = PhaseQuery {
            header: Header::new(ffx::QUERY_UPSCALE_JITTER_PHASE_COUNT),
            render_width: 853,
            display_width: 1280,
            out: &mut phase_count,
        };
        assert_eq!(
            query(std::ptr::null_mut(), (&mut pq as *mut PhaseQuery).cast()),
            ffx::OK
        );
        assert!(phase_count >= 16);

        let (mut jx, mut jy) = (0.0f32, 0.0f32);
        let mut jq = JitterQuery {
            header: Header::new(ffx::QUERY_UPSCALE_JITTER_OFFSET),
            index: 0,
            count: phase_count,
            out_x: &mut jx,
            out_y: &mut jy,
        };
        assert_eq!(
            query(std::ptr::null_mut(), (&mut jq as *mut JitterQuery).cast()),
            ffx::OK
        );
        assert!((jx - 0.0).abs() < 1e-6);
        assert!((jy - (1.0 / 3.0 - 0.5)).abs() < 1e-5);

        let mut mem = [99u64; 2];
        let mut mq = MemoryQuery {
            header: Header::new(ffx::QUERY_UPSCALE_GPU_MEMORY),
            out: mem.as_mut_ptr(),
        };
        assert_eq!(
            query(std::ptr::null_mut(), (&mut mq as *mut MemoryQuery).cast()),
            ffx::OK
        );
        assert_eq!(mem, [0, 0]);
    }
}
