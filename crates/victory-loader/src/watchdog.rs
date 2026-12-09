//! The title's watchdog (`VICTORY_NO_WATCHDOG=1`; off without it).
//!
//! The title ends its own process when its main thread has not advanced for
//! about 30 one-second ticks: the handler the watchdog calls writes a
//! constant to address 0 (`game_scarlett_master.exe` 1.0.2.1, image offset
//! +0x23cf683: `mov dword ptr [0], 0x4d8bd421`), and the code after its call
//! (+0x2215c35) has a fallback fault of its own (`mov dword ptr [0], 0 ;
//! int3`), for the handler is not expected to return. On a host much slower
//! than the console, the first scene's load takes longer than the watchdog
//! allows, and the title kills itself while the data it waits for is still
//! on its way (the black screen before the fault).
//!
//! Here the call into the handler becomes a jump over the call, the fallback
//! fault and the bytes between, to the continuation after them, and both
//! faults become no-operations, so the wait goes on as long as the load
//! needs. The switch is off by default; each place is changed only if the
//! exact bytes are there first.

use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// Whether the switch asks for the patch.
pub fn asked() -> bool {
    std::env::var_os("VICTORY_NO_WATCHDOG").is_some_and(|v| v == "1")
}

/// What a site holds and what replaces it.
struct Site {
    at: usize,
    there: &'static [u8],
    code: &'static [u8],
    note: &'static str,
}

/// +0x2215c33: the `call rax` into the handler (its return address,
/// +0x2215c35, is where the fallback fault begins). The jump lands at
/// +0x2215c41, the continuation after the punish branch.
const CALL: Site = Site {
    at: 0x2215c33,
    there: &[0xFF, 0xD0],
    code: &[0xEB, 0x0C],
    note: "the call into the watchdog's handler",
};

/// +0x2215c35: the fallback fault after the call (`mov dword ptr [0], 0`,
/// 11 bytes, and whatever dead bytes follow to the continuation at
/// +0x2215c41). Reached by nothing once the call is a jump — but a run
/// that died at exactly this address says some way into the punish branch
/// reaches it with the call still made (the handler, whose own fault is
/// gone, returns to it): so the whole span is made no-operations, its
/// first seven bytes verified (the `mov`'s opcodes and its displacement;
/// what follows is the immediate and dead bytes, and is no-operated
/// whatever it holds).
const FALLBACK_FAULT: Site = Site {
    at: 0x2215c35,
    there: &[0xC7, 0x04, 0x25, 0x00, 0x00, 0x00, 0x00],
    code: &[0x90; 12],
    note: "the fallback fault after the call",
};

/// +0x23cf683: the handler's own fault (`mov dword ptr [0], 0x4d8bd421`, 11
/// bytes), so that any other way into the handler returns instead.
const HANDLER_FAULT: Site = Site {
    at: 0x23cf683,
    there: &[0xC7, 0x04, 0x25, 0x00, 0x00, 0x00, 0x00, 0x21, 0xD4, 0x8B, 0x4D],
    code: &[0x90; 11],
    note: "the watchdog handler's fault",
};

/// Changes the sites in the image of `size` bytes at `base`, and says what
/// became of each in the log. The call into the handler is verified first:
/// without it the rest of the patch makes no sense, and nothing is changed.
///
/// # Safety
/// The image stays mapped and no thread runs its code yet.
#[cfg(windows)]
pub unsafe fn apply(base: usize, size: usize) {
    let all = [CALL, FALLBACK_FAULT, HANDLER_FAULT];
    let ready = (|| {
        let at = base + CALL.at;
        if CALL.at + CALL.there.len() > size {
            return false;
        }
        // SAFETY: inside the mapped image (checked above).
        let have = unsafe { std::slice::from_raw_parts(at as *const u8, CALL.there.len()) };
        have == CALL.there
    })();
    if !ready {
        tracing::warn!(
            site = %format!("{:#x}", CALL.at),
            "watchdog: not patched, the title's bytes at the call are not the ones expected (another build?) (VICTORY_NO_WATCHDOG=1)"
        );
        return;
    }
    for site in all {
        let done = (|| {
            if site.at.checked_add(site.there.len()).is_none_or(|end| end > size) {
                return "outside the image";
            }
            let at = base + site.at;
            // SAFETY: inside the mapped image (checked above).
            let have = unsafe { std::slice::from_raw_parts(at as *const u8, site.there.len()) };
            if have != site.there {
                return "the bytes there are not the ones expected (another build?)";
            }
            let mut old = 0;
            // SAFETY: the site's bytes, made writable for this and put back;
            // nothing runs them yet.
            unsafe {
                if VirtualProtect(
                    at as *const _,
                    site.code.len(),
                    PAGE_EXECUTE_READWRITE,
                    &mut old,
                ) == 0
                {
                    return "Windows would not make it writable";
                }
                std::ptr::copy_nonoverlapping(site.code.as_ptr(), at as *mut u8, site.code.len());
                VirtualProtect(at as *const _, site.code.len(), old, &mut old);
                FlushInstructionCache(GetCurrentProcess(), at as *const _, site.code.len());
            }
            ""
        })();
        if done.is_empty() {
            tracing::info!(
                site = %format!("{:#x}", site.at),
                "watchdog: {note} patched (VICTORY_NO_WATCHDOG=1)",
                note = site.note
            );
        } else {
            tracing::warn!(
                site = %format!("{:#x}", site.at),
                why = done,
                "watchdog: {note} left as it is",
                note = site.note
            );
        }
    }
}
