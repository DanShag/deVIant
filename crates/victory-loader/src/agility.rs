//! Reads the DirectX 12 Agility SDK version exported by an app-local
//! `D3D12\D3D12Core.dll` before delay-loaded `d3d12.dll` is initialized.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Foundation::FreeLibrary;
use windows_sys::Win32::System::LibraryLoader::{
    DONT_RESOLVE_DLL_REFERENCES, GetProcAddress, LoadLibraryExW,
};

/// Reads the exported `D3D12SDKVersion` `u32` from `path` without executing its
/// `DllMain` or loading its imports. Returns `None` if the file or symbol is absent.
pub fn read_sdk_version(path: &Path) -> Option<u32> {
    if !path.is_file() {
        return None;
    }
    let wide: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is NUL-terminated; `DONT_RESOLVE_DLL_REFERENCES` maps the
    // PE image data-only so it can be queried safely via `GetProcAddress`.
    let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), DONT_RESOLVE_DLL_REFERENCES) };
    if module.is_null() {
        return None;
    }
    // SAFETY: `module` is a mapped module handle freed below; if present,
    // `D3D12SDKVersion` in `D3D12Core.dll` is an exported 4-byte `uint32_t`.
    let version = unsafe {
        let sym = GetProcAddress(module, c"D3D12SDKVersion".as_ptr().cast());
        let ver = sym.map(|proc_addr| *(proc_addr as *const u32));
        FreeLibrary(module);
        ver
    };
    version.filter(|&v| v >= 4)
}

/// Checks `<exe_dir>\D3D12\D3D12Core.dll` and returns its exported
/// `D3D12SDKVersion` if present.
pub fn exe_local_sdk_version() -> Option<u32> {
    let exe = std::env::current_exe().ok()?;
    let core = exe.parent()?.join("D3D12").join("D3D12Core.dll");
    read_sdk_version(&core)
}

/// Logs the app-local Agility SDK version after logging initialization.
pub fn log_configured(version: u32) {
    tracing::info!(sdk_version = version, "agility SDK configured from D3D12\\D3D12Core.dll");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_agility_core_returns_none() {
        let missing = Path::new(r"Z:\nonexistent-deviant-test-dir\D3D12\D3D12Core.dll");
        assert_eq!(read_sdk_version(missing), None);
    }

    #[test]
    fn system_d3d12_core_exports_sdk_version_when_present() {
        let sys = Path::new(r"C:\Windows\System32\D3D12Core.dll");
        if sys.is_file() {
            let ver = read_sdk_version(sys).expect("System32 D3D12Core.dll should export D3D12SDKVersion");
            assert!(ver >= 4, "unexpected D3D12SDKVersion {ver}");
        }
    }
}
