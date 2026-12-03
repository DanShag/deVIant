# deVIant Launcher

## Use on Windows

Open `target/release/deviant-launcher.exe` from the workspace or place
the launcher next to a compatible `victory.exe`. Auto Detect checks
the executable directory and local Cargo profiles, then selects the most
recently modified candidate. A manually selected executable stays selected
and validation warns when it finds a newer candidate. Validation checks the
CLI contract, directory policy, space and write access, then uses the
runtime to inspect and bind the package with the selected console profile.
Binding fills the prepared-image cache without starting the title.

Settings are stored atomically under `%LOCALAPPDATA%/deVIant Launcher`.
Set `DEVIANT_LAUNCHER_HOME` to an external absolute path to isolate a
test profile. On first run and when asked to auto-detect, the launcher can
import existing runtime paths. The current launcher choices are passed both
in a generated `victory.toml` and as the higher-priority runtime variables.
The child process starts with inherited `VICTORY_*` experiments filtered
out. Hardware D3D12 is explicit (`VICTORY_D3D12_WARP=0`).

Use an empty cache folder to enable clearing the `shaders` and `pipelines`
subdirectories. Existing cache folders can be used or warmed as-is. The
launcher requires game files, cache and persistent data to use separate
locations. An optional log directory can be on a different disk. Each job
keeps its local output up to 16 MiB. The public report includes the title
identity, profile, runtime switches and process outcome from structured
fields. Local paths and raw output stay in the local diagnostics view.

## Implementation plan

1. Add a Windows eframe/Glow application to the existing Cargo workspace. Use the existing banner as the embedded source for the wordmark.
2. Share D3D12 capability queries with the runtime. Probe the default hardware adapter asynchronously and let the runtime choose its native and fallback paths.
3. Persist launcher settings atomically. Use a generated runtime configuration, a clean child environment and an explicit Series S or Series X argument.
4. Use the runtime CLI for validation, game execution, shader precompilation and pipeline warming. Stream local logs and build public reports from an allowlist.
5. Verify the locked builds, asset policy, native UI and a Series S hardware launch before recording results.

## Experimental pre-release

Build both executables in a Windows x64 CI job with the pinned toolchain:

```powershell
cargo build --locked --release -p victory -p deviant-launcher
```

Stage `deviant-launcher.exe`, `victory.exe`, required redistributable runtime libraries, README and LICENSE in an external staging folder. Generate SHA-256 checksums for the staged files, then archive the folder. Test the archive on a Windows 11 x64 system with the supported GPU driver from a normal user account without Rust, Cargo or Visual Studio Build Tools. The runtime can need the Microsoft Visual C++ Redistributable, depending on how the binaries were linked.

Before publishing, provide corresponding source and build instructions under GPL-3.0-or-later, review dependency licenses and notices, and resolve distribution rights for the BCPack tables embedded in `victory.exe`. The current repository exception does not establish redistribution rights. Inspect the archive for proprietary game material, including derived shaders, caches and captures. Publication is a separate maintainer decision.
