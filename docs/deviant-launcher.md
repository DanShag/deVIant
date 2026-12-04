# deVIant Launcher

## Use on Windows

Open `target/release/deviant-launcher.exe` from the workspace or place
it next to a compatible `victory.exe`. Select a game package in **Game
Setup**. **Auto Configure** fills unset locations and applies Recommended
with Series S and hardware-dependent runtime defaults. Changes save
automatically and validation follows after a short pause. Use a known
Release or Diag build for gameplay.

## Play and Game Setup

The Play split button offers the regular launch, shader and pipeline
preparation followed by launch, diagnostic frame logging for builds
with diagnostics, and the exact local PowerShell 7 process command.
The command includes the working directory, argv, selected environment
and redirection. The launcher filters inherited `VICTORY_*` environment
variables and applies the current profile's explicit overrides.

The runtime list discovers `victory.exe` beside the launcher and
`target/release` and `target/diag` in the workspace. Saved executables
can live elsewhere. Build details include version, commit when present,
modification time and BLAKE3. The Cargo directory is a hint. Where supported,
`build-info` supplies diagnostics and debug-assertion information. Enable
Developer Mode in Settings to use Debug. A rebuild at the same path triggers
revalidation without switching executables.

The first named profile migrates the former `launcher.toml` settings.
`profiles.toml` is the atomic record of profile names, current choices and
the previous profile. A profile stores its runtime, Series S/X, preset,
overrides, optional title arguments and automatic preparation preference.
Storage, launcher language and saved runtime paths are shared. Profile
TOML import and export contain launch settings including a local runtime
path. Diagnostic exports use a separate allowlist of public fields.

## Shaders, storage and diagnostics

**Prepare Shaders & Pipelines** runs supported stages in order. `victory
shaders` finds and translates package shaders for the configured D3D12
host. `victory warm --used` can work once the cache has Pipeline Book
records and a list of used pipelines. Enable Pipeline Book under Developer
Tools for a recording run. First-time scenes can still need pipelines.
The shader count includes only programs recognized by the scan.

When the runtime offers `cache-info`, the launcher records shader
preparation by runtime translation key and game package. Auto preparation
reuses the report across compatible builds. **Verify Cache** checks the
key and the local preparation report. Run **Precompile Shaders** again to
scan the package and let the runtime repair unreadable entries. Older
runtimes offer manual preparation. Storage can safely clear individual
derived cache groups in a launcher-managed folder after confirmation.

Settings live under `%LOCALAPPDATA%/deVIant Launcher`. Set
`DEVIANT_LAUNCHER_HOME` to an external absolute path to isolate a test.
Keep game files, derived cache and persistent data in separate locations.
Storage reports the actual paths and volume space, and can back up saves
to a separate user-selected directory.

Diagnostics keeps a bounded searchable tail and writes full local logs
while disk space permits. Developer Tools presents runtime overrides and
profile differences. A last known good configuration requires explicit
confirmation after entering gameplay. File validation, runtime creation
and a successful shader scan have independent statuses.

See [the launcher rework notes](launcher-rework.md) for the runtime
boundary, UI design and measured results.

## Experimental pre-release

Build both executables in a Windows x64 CI job with the pinned toolchain:

```powershell
cargo build --locked --release -p victory -p deviant-launcher
```

Stage `deviant-launcher.exe`, `victory.exe`, required redistributable runtime libraries, README and LICENSE in an external staging folder. Generate SHA-256 checksums for the staged files, then archive the folder. Test the archive on a Windows 11 x64 system with the supported GPU driver from a normal user account without Rust, Cargo or Visual Studio Build Tools. The runtime can need the Microsoft Visual C++ Redistributable, depending on how the binaries were linked.

Before publishing, provide corresponding source and build instructions under GPL-3.0-or-later, review dependency licenses and notices, and resolve distribution rights for the BCPack tables embedded in `victory.exe`. The current repository exception does not establish redistribution rights. Inspect the archive for proprietary game material, including derived shaders, caches and captures. Publication is a separate maintainer decision.
