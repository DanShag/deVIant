//! Title watchdog disarming (`VICTORY_NO_WATCHDOG=1`), ported from
//! `trustno1-coder/VIctory-NVIDIA` and deVIant PR #24 (GPL-3.0-or-later).
//!
//! When the title's main thread stops advancing for roughly 30 seconds (such as
//! a cold shader-cache compile on slower hardware), the title's watchdog raises
//! an intentional null-pointer write. With `VICTORY_NO_WATCHDOG=1`, each known
//! site is verified against the exact console instructions before patching.

use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// Whether `VICTORY_NO_WATCHDOG=1` asks to disarm the title's watchdog.
pub fn asked() -> bool {
    std::env::var_os("VICTORY_NO_WATCHDOG").is_some_and(|v| v == "1")
}

struct Site {
    at: usize,
    there: &'static [u8],
    code: &'static [u8],
    note: &'static str,
}

/// `+0x2215c33`: `call rax` into the handler; skip to `+0x2215c41` (12 bytes ahead).
const CALL: Site = Site {
    at: 0x2215c33,
    there: &[0xFF, 0xD0],
    code: &[0xEB, 0x0C],
    note: "the call into the watchdog's handler",
};

/// `+0x2215c35`: fallback `mov dword ptr [0], 0` + trailing dead bytes to `+0x2215c41`.
const FALLBACK_FAULT: Site = Site {
    at: 0x2215c35,
    there: &[0xC7, 0x04, 0x25, 0x00, 0x00, 0x00, 0x00],
    code: &[0x90; 12],
    note: "the fallback fault after the call",
};

/// `+0x23cf683`: handler's `mov dword ptr [0], 0x4d8bd421`.
const HANDLER_FAULT: Site = Site {
    at: 0x23cf683,
    there: &[0xC7, 0x04, 0x25, 0x00, 0x00, 0x00, 0x00, 0x21, 0xD4, 0x8B, 0x4D],
    code: &[0x90; 11],
    note: "the watchdog handler's fault",
};

fn guard_matches(base: usize, size: usize) -> bool {
    let Some(end) = CALL.at.checked_add(CALL.there.len()) else {
        return false;
    };
    if end > size {
        return false;
    }
    let at = base + CALL.at;
    // SAFETY: `at..at + CALL.there.len()` lies inside the mapped image of `size` bytes.
    let have = unsafe { std::slice::from_raw_parts(at as *const u8, CALL.there.len()) };
    have == CALL.there
}

fn patch_site(base: usize, size: usize, site: &Site) -> &'static str {
    let Some(end) = site.at.checked_add(site.code.len().max(site.there.len())) else {
        return "outside the image";
    };
    if end > size {
        return "outside the image";
    }
    let at = base + site.at;
    // SAFETY: `at..at + site.there.len()` lies inside the mapped image of `size` bytes.
    let have = unsafe { std::slice::from_raw_parts(at as *const u8, site.there.len()) };
    if have != site.there {
        return "the bytes there are not the ones expected (another build?)";
    }
    let mut old = 0;
    // SAFETY: `at..at + site.code.len()` lies inside the image and no title thread is running yet.
    unsafe {
        if VirtualProtect(at as *const _, site.code.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return "Windows would not make it writable";
        }
        std::ptr::copy_nonoverlapping(site.code.as_ptr(), at as *mut u8, site.code.len());
        VirtualProtect(at as *const _, site.code.len(), old, &mut old);
        FlushInstructionCache(GetCurrentProcess(), at as *const _, site.code.len());
    }
    ""
}

/// Disarms the verified watchdog sites in the mapped image of `size` bytes at `base`.
///
/// # Safety
/// `base..base + size` must be readable memory belonging to the mapped image,
/// and no thread may be executing it yet.
pub unsafe fn apply(base: usize, size: usize) {
    if !guard_matches(base, size) {
        tracing::warn!(
            site = %format!("{:#x}", CALL.at),
            "watchdog: not patched, the title's bytes at the call are not the ones expected (another build?) (VICTORY_NO_WATCHDOG=1)"
        );
        return;
    }
    for site in [CALL, FALLBACK_FAULT, HANDLER_FAULT] {
        let err = patch_site(base, size, &site);
        if err.is_empty() {
            tracing::info!(
                site = %format!("{:#x}", site.at),
                "watchdog: {note} patched (VICTORY_NO_WATCHDOG=1)",
                note = site.note
            );
        } else {
            tracing::warn!(
                site = %format!("{:#x}", site.at),
                why = err,
                "watchdog: {note} left as it is",
                note = site.note
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mismatch_at_call_leaves_image_untouched() {
        let mut buf = vec![0xAAu8; HANDLER_FAULT.at + HANDLER_FAULT.code.len() + 16];
        buf[HANDLER_FAULT.at..HANDLER_FAULT.at + HANDLER_FAULT.there.len()]
            .copy_from_slice(HANDLER_FAULT.there);
        let snap = buf.clone();
        // SAFETY: `buf` spans `buf.len()` exclusively in this test.
        unsafe { apply(buf.as_mut_ptr() as usize, buf.len()) };
        assert_eq!(buf, snap);
    }

    #[test]
    fn undersized_buffer_is_ignored_without_panicking() {
        let mut buf = vec![0x55u8; 64];
        let snap = buf.clone();
        // SAFETY: `buf` spans `buf.len()` exclusively in this test.
        unsafe { apply(buf.as_mut_ptr() as usize, buf.len()) };
        assert_eq!(buf, snap);
    }

    #[test]
    fn exact_sites_are_patched_in_place() {
        let mut buf = vec![0u8; HANDLER_FAULT.at + HANDLER_FAULT.code.len() + 16];
        buf[CALL.at..CALL.at + CALL.there.len()].copy_from_slice(CALL.there);
        buf[FALLBACK_FAULT.at..FALLBACK_FAULT.at + FALLBACK_FAULT.there.len()]
            .copy_from_slice(FALLBACK_FAULT.there);
        buf[HANDLER_FAULT.at..HANDLER_FAULT.at + HANDLER_FAULT.there.len()]
            .copy_from_slice(HANDLER_FAULT.there);

        // SAFETY: `buf` spans `buf.len()` exclusively in this test.
        unsafe { apply(buf.as_mut_ptr() as usize, buf.len()) };

        assert_eq!(&buf[CALL.at..CALL.at + CALL.code.len()], CALL.code);
        assert_eq!(
            &buf[FALLBACK_FAULT.at..FALLBACK_FAULT.at + FALLBACK_FAULT.code.len()],
            FALLBACK_FAULT.code
        );
        assert_eq!(
            &buf[HANDLER_FAULT.at..HANDLER_FAULT.at + HANDLER_FAULT.code.len()],
            HANDLER_FAULT.code
        );
    }
}
