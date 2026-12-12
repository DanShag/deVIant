//! Trims cold NVIDIA DXCache mappings from the Windows working set.
//!
//! Ported from `skuza/vodka` (`larp-gpu/src/drivercache.rs`, GPL-3.0-or-later).
//!
//! `VICTORY_DRIVER_CACHE_TRIM`:
//! - unset or `"1"`: trims cold `*\NVIDIA\DXCache\*` mapped views every 60s (default).
//! - `"0"` or `"off"`: disabled.
//! - `"report"`: logs working-set residency without trimming.
//! - `"<N>"` (`N >= 2`): trims every `N` seconds.

use std::sync::Once;
use std::time::{Duration, Instant};

const LOOKS: u32 = 5;
const PIECE: usize = 64 << 20;
const PAGE: usize = 4096;

fn parse_switch(v: &str) -> Option<(u64, bool)> {
    match v.trim() {
        "report" => Some((60, false)),
        "1" => Some((60, true)),
        "0" | "off" | "false" | "no" => None,
        s => s.parse::<u64>().ok().filter(|&n| n >= 2).map(|n| (n, true)),
    }
}

fn switch() -> Option<(u64, bool)> {
    let v = std::env::var("VICTORY_DRIVER_CACHE_TRIM").unwrap_or_else(|_| "1".to_owned());
    parse_switch(&v)
}

fn is_driver_cache(path: &str) -> bool {
    path.to_ascii_lowercase().contains("\\nvidia\\dxcache\\")
}

/// Starts the low-priority NVIDIA DXCache working-set trimmer once per process.
pub(crate) fn start() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let Some((every, trim)) = switch() else {
            return;
        };
        if let Err(error) = std::thread::Builder::new()
            .name("victory-driver-cache".into())
            .spawn(move || run(every, trim))
        {
            tracing::warn!(%error, "could not start the driver cache trimmer");
        }
    });
}

#[derive(Clone, PartialEq, Eq)]
struct CacheView {
    base: usize,
    len: usize,
    path: String,
}

fn run(every: u64, trim: bool) {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_IDLE,
    };
    // SAFETY: lower only this maintenance thread to IDLE priority.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_IDLE);
    }
    let mut done: Vec<CacheView> = Vec::new();
    for look in 1..=LOOKS {
        std::thread::sleep(Duration::from_secs(every));
        let t0 = Instant::now();
        let views = find();
        done.retain(|view| views.contains(view));
        let mapped: u64 = views.iter().map(|v| v.len as u64).sum();
        let fresh: Vec<_> = views.iter().filter(|v| !done.contains(v)).collect();
        let back: u64 = if !trim {
            done.iter().map(|v| resident(v.base, v.len)).sum()
        } else {
            0
        };
        let before: u64 = if !trim {
            fresh.iter().map(|v| resident(v.base, v.len)).sum()
        } else {
            0
        };
        let mut skipped = 0;
        if trim && !fresh.is_empty() {
            for &view in &fresh {
                let missed = take_out(view);
                skipped += missed;
                if missed == 0 {
                    done.push(view.clone());
                }
            }
        }
        let mb = |b: u64| b >> 20;
        tracing::info!(
            "driver shader cache (VICTORY_DRIVER_CACHE_TRIM), look {look} of {LOOKS}: {} views of {} MB mapped; new views {} {}; skipped {}; {} ms",
            views.len(),
            mb(mapped),
            fresh.len(),
            if trim {
                if fresh.is_empty() {
                    "already trimmed".to_owned()
                } else {
                    "trimmed from working set".to_owned()
                }
            } else {
                format!(
                    "with {} MB in working set (report: left in); earlier {} MB resident",
                    mb(before),
                    mb(back),
                )
            },
            skipped,
            t0.elapsed().as_millis(),
        );
    }
}

fn query(at: usize) -> Option<windows_sys::Win32::System::Memory::MEMORY_BASIC_INFORMATION> {
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    // SAFETY: zero-initialized plain POD filled by VirtualQuery.
    let mut m: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: valid out buffer of exact struct size.
    (unsafe { VirtualQuery(at as *const _, &mut m, size_of_val(&m)) } != 0).then_some(m)
}

fn mapped_path(at: usize) -> Option<String> {
    use windows_sys::Win32::System::ProcessStatus::K32GetMappedFileNameW;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut name = [0u16; 1024];
    // SAFETY: current process handle and bounded output buffer.
    let n = unsafe {
        K32GetMappedFileNameW(
            GetCurrentProcess(),
            at as *const _,
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    (n > 0 && (n as usize) < name.len()).then(|| String::from_utf16_lossy(&name[..n as usize]))
}

fn skip_allocation(alloc_base: usize, from: usize) -> usize {
    let mut lo = from;
    let mut step = 64usize << 10;
    let mut hi: Option<usize> = None;
    while let Some(probe) = lo.checked_add(step) {
        if let Some(m) = query(probe)
            && m.AllocationBase as usize == alloc_base
        {
            lo = (m.BaseAddress as usize).saturating_add(m.RegionSize);
            step = step.saturating_mul(2).min(1usize << 30);
        } else {
            hi = Some(probe);
            break;
        }
    }
    let Some(mut hi) = hi else {
        return lo;
    };
    while lo < hi {
        let mid = lo + ((hi - lo) / 2);
        let aligned = mid & !(PAGE - 1);
        if aligned <= lo {
            if let Some(m) = query(lo)
                && m.AllocationBase as usize == alloc_base
            {
                lo = (m.BaseAddress as usize).saturating_add(m.RegionSize);
            }
            break;
        }
        if let Some(m) = query(aligned)
            && m.AllocationBase as usize == alloc_base
        {
            lo = (m.BaseAddress as usize).saturating_add(m.RegionSize);
        } else {
            hi = aligned;
        }
    }
    lo
}

fn find() -> Vec<CacheView> {
    use windows_sys::Win32::System::Memory::MEM_MAPPED;
    const MIN_CACHE_REGION: usize = 4 << 20;
    let mut views = Vec::new();
    let mut at = 0usize;
    let mut steps = 0u32;
    while let Some(m) = query(at) {
        let base = m.BaseAddress as usize;
        let mut next = base.checked_add(m.RegionSize);
        if m.Type == MEM_MAPPED {
            let alloc = m.AllocationBase as usize;
            if alloc == base {
                let len = view_len(base);
                if len >= MIN_CACHE_REGION
                    && let Some(path) = mapped_path(base).filter(|p| is_driver_cache(p))
                {
                    views.push(CacheView { base, len, path });
                }
                if len > 0 {
                    next = base.checked_add(len);
                }
            } else if alloc != 0 {
                let end = skip_allocation(alloc, base.saturating_add(m.RegionSize));
                if end > base {
                    next = Some(end);
                }
            }
        } else if !m.AllocationBase.is_null() {
            let end = skip_allocation(
                m.AllocationBase as usize,
                base.saturating_add(m.RegionSize),
            );
            if end > base {
                next = Some(end);
            }
        }
        steps = steps.wrapping_add(1);
        if steps.is_multiple_of(128) {
            std::thread::sleep(Duration::from_millis(1));
        }
        match next {
            Some(n) if n > at => at = n,
            _ => break,
        }
    }
    views
}

fn view_len(base: usize) -> usize {
    let Some(m) = query(base) else {
        return 0;
    };
    if m.AllocationBase as usize != base {
        return 0;
    }
    let end = skip_allocation(base, (m.BaseAddress as usize).saturating_add(m.RegionSize));
    end.saturating_sub(base)
}

fn still_view(base: usize, at: usize) -> bool {
    query(at).is_some_and(|m| {
        m.Type == windows_sys::Win32::System::Memory::MEM_MAPPED
            && m.AllocationBase as usize == base
    })
}

fn resident(base: usize, len: usize) -> u64 {
    use windows_sys::Win32::System::ProcessStatus::K32QueryWorkingSetEx;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut q: Vec<[usize; 2]> = Vec::with_capacity(PIECE / PAGE);
    let mut pages = 0u64;
    let mut at = base;
    while at < base + len {
        let n = PIECE.min(base + len - at);
        q.clear();
        q.extend((0..n / PAGE).map(|i| [at + i * PAGE, 0]));
        // SAFETY: current process handle and initialized query array.
        if unsafe {
            K32QueryWorkingSetEx(
                GetCurrentProcess(),
                q.as_mut_ptr().cast(),
                size_of_val(&q[..]) as u32,
            )
        } != 0
        {
            pages += q.iter().filter(|e| e[1] & 1 != 0).count() as u64;
        }
        at += n;
        std::thread::sleep(Duration::from_millis(1));
    }
    pages * PAGE as u64
}

fn take_out(view: &CacheView) -> usize {
    use windows_sys::Win32::System::Memory::VirtualUnlock;
    let mut skipped = 0;
    let mut at = view.base;
    while at < view.base + view.len {
        let n = PIECE.min(view.base + view.len - at);
        if still_view(view.base, at) && mapped_path(at).is_some_and(|p| p == view.path) {
            // SAFETY: unpinning a verified driver cache mapped view chunk drops it from the working set.
            unsafe { VirtualUnlock(at as *const _, n) };
        } else {
            skipped += 1;
        }
        at += n;
        std::thread::sleep(Duration::from_millis(1));
    }
    skipped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_nvidia_dxcache_paths() {
        assert!(is_driver_cache(
            r"\Device\HarddiskVolume3\Users\Test\AppData\LocalLow\NVIDIA\DXCache\abc.nvph"
        ));
        assert!(is_driver_cache(r"c:\nvidia\dxcache\foo.bin"));
        assert!(!is_driver_cache(r"c:\games\shader.cache"));
    }

    #[test]
    fn parses_driver_cache_trim_switch() {
        assert_eq!(parse_switch("1"), Some((60, true)));
        assert_eq!(parse_switch("report"), Some((60, false)));
        assert_eq!(parse_switch("0"), None);
        assert_eq!(parse_switch("off"), None);
        assert_eq!(parse_switch("30"), Some((30, true)));
        assert_eq!(parse_switch("invalid"), None);
    }
}
