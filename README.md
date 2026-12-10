# DeVIant

**A different path to modern rendering on older hardware.**

![deVIant — Still in the Game](docs/branding/banner.png)

An experimental fork of [VIctory](https://github.com/Marvisak/VIctory), focused on mesh shader emulation, rendering accuracy, and performance on GPUs without native mesh shader support.

![Status](https://img.shields.io/badge/status-experimental-orange) ![Platform](https://img.shields.io/badge/platform-Windows%20x64-blue) ![API](https://img.shields.io/badge/graphics-Direct3D%2012-blue) ![Language](https://img.shields.io/badge/language-Rust-orange) ![License](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)

DeVIant extends the existing Xbox Series compatibility layer with a portable graphics path for hardware that falls outside native mesh shader requirements. The primary development target is NVIDIA Pascal, starting with the GeForce GTX 1070. This is a work in progress, not a finished PC port or a general-purpose emulator.

## Performance

### Primary test system

| Component | Configuration |
| --- | --- |
| CPU | AMD Ryzen 7 5700X |
| GPU | ASUS ROG Strix GeForce GTX 1070 OC, 8 GB (Pascal) |
| RAM | 32 GB DDR4-3600 |
| Graphics API | Direct3D 12, hardware rendering (`VICTORY_D3D12_WARP=0` / unset) |
| Console profile | Xbox Series S (`--console series-s`) |
| Scene / output | 1280 × 720 scene targets observed; title's native FSR4 NewBE upscaler to 1920 × 1080 swap chain active by default (`VICTORY_HOST_UPSCALE=0` / unset); host 2-pass TAAU + RCAS available opt-in (`VICTORY_HOST_UPSCALE=1`) |
| Frame generation | None added by DeVIant |
| FSR 3.1 | Not yet integrated (title's native FSR4 NewBE active by default; opt-in host 2-pass TAAU + RCAS also present) |

### GTX 1070 benchmarks

Local development measurements on the system above using `diag` builds (`--profile diag --features diagnostics`, Debug Layer, capture and `VICTORY_GPU_TIMING` disabled), the Series S profile, hardware rendering, and the default graphics path unless noted. These are single-machine engineering measurements rather than minimum performance guarantees. Note that the Dec 10 benchmark rows below were recorded while `VICTORY_HOST_UPSCALE=1` was still the default; native FSR4 NewBE (`VICTORY_HOST_UPSCALE=0` / unset) is now default for substantially cleaner motion image quality with comparable median throughput (with slightly heavier tail drops).

| Date / build or run | Scene / configuration | Run duration | Median frame time | FPS equivalent |
| --- | --- | ---: | ---: | ---: |
| Dec 10 / `f9fd06e` | Interior (late steady-state, `fr>=2000`) — defaults, warm cache | 245 s | 69.15 ms | 14.46 |
| Dec 10 / `f9fd06e` | Interior (full steady-state, `fr>=1550`) — defaults, warm cache | 245 s | 72.08 ms | 13.87 |
| Dec 10 / `f1c6092` | Exterior house / porch — defaults, warm cache (`diag`) | 185 s | 82.35 ms | 12.14 |
| Dec 10 / `f9fd06e` | Exterior house / porch — defaults, warm cache (`diag` / `release`) | 190 s | 84.27 / 84.8 ms | 11.87 / 11.79 |
| Dec 10 / `f9fd06e` | Exterior movement + camera turn (`fr 1830–2420`) — defaults | 200 s | 89.81 ms | 11.13 |
| Dec 10 / `f9fd06e` | Exterior daytime phone open (`fr>=2420`) — defaults | 200 s | 74.84 ms | 13.36 |
| Dec 7 / `ee980e4` | Interior apartment — defaults, warm cache (desktop capture active) | 225 s | 80.51 ms | 12.42 |
| Dec 7 / `ee980e4` | Exterior house / porch (`[75–120 s]`) — defaults, warm cache (desktop capture active) | 190 s | 95.58 ms | 10.46 |
| Dec 7 / `ee980e4` | Exterior deck / movement (`[120–190 s]`) — defaults, warm cache (desktop capture active) | 190 s | 97.77 ms | 10.23 |
| Dec 6 / `43b7e9c` | Exterior house / porch (`[75–120 s]`) — defaults, clean desktop | 195 s | 88.25–89.19 ms | 11.21–11.33 |
| Dec 6 / `43b7e9c` | Exterior street view — defaults, prior to 8 GiB VRAM tuning | 195 s | 111.55–113.44 ms | 8.82–8.96 |
| Dec 2 / `d21a588` | Interior prologue — defaults (s. 190–240: p95 `169.90 ms`, 4 intervals > 200 ms) | 245 s | 119.81 ms | 8.35 |
| Nov 27 / `144912` | Interior prologue — eight-source indirect batching | 245 s | 101.70 ms | 9.83 |
| Nov 27 / `134300` | Interior prologue — Phase E baseline | Not recorded | 119.05 ms | 8.40 |

Measurement notes:
- **Current stability (`f9fd06e` / `f2a6a1c`)**: `VICTORY_D3D12_DEBUG=1` + `VICTORY_NO_WATCHDOG=1` passed through `frame=2186` with `0` D3D12 errors/warnings (`id=538/646/1378=0`), `0` `nvlddmkm` resets, and `0.00` indirect overflow. Peak VRAM on exterior `SARC0000` dropped from `7072 MiB` to `6742 MiB` (`-330 MiB`), and GPU power utilization rose from `~91 W` to `101.2 W` (`--release`) at `99%` GPU busy (`0.0 ms` GPU idle).
- **GPU frame-time shift (`VICTORY_GPU_TIMING=1900`, `9a19bf9 -> f1c6092`)**: Single-pass corner mesh lowering (`682/683`, `99.85%` coverage) plus Zero-GS hardware-interpolated barycentrics (`0/691` corner GS, `0/461` VS GS) cut timed GPU mesh cost from `140.0 ms` down to `21.6 ms` (`-84.6%`) and total timed GPU command cost from `198.3 ms` to `84.7 ms` (`-57.3%`). Non-mesh compute (`dispatch 30.1 ms` + `indirect 26.4 ms`) and `alias copy` (`2.75 ms`) now dominate the remaining frame time.
- **Async submission trade-off**: While `VICTORY_ASYNC_SUBMIT=1` improved Dec 2 indoor prologue tail pacing (median draw counts differed: `5,042` vs `4,449`), testing on `43b7e9c` regressed the exterior street scene to `123.10–130.30 ms` with higher wait time and VRAM usage. Async submission therefore remains opt-in (`0` by default).

### Performance targets

Current default-quality native `1280 × 720` runs reach **~12 FPS** (`82.35–84.8 ms`) on exterior porch/movement scenes and **~13.9–14.5 FPS** (`69.15–72.08 ms`) indoors on GTX 1070. The active milestones are:

1. **15+ FPS (`<= 66.7 ms`)** on native exterior scenes without resolution scaling or quality reductions by optimizing remaining non-mesh compute passes (`dispatch`/`indirect` `56.5 ms`), `Wave64` lowering, and `alias copy`.
2. **20+ FPS** with accurate rendering while validating RDNA 1 and additional GPU families.

## Hardware compatibility

| GPU family | Status |
| --- | --- |
| NVIDIA Pascal (GTX 10 series) | GTX 1070 primary target (~12 FPS exterior, ~14 FPS interior at native `1280 × 720`); GTX 1080 Ti (earlier community report) unverified on current builds; other models unverified |
| NVIDIA Maxwell (GTX 900 series) / Turing (GTX 16 series) | Not tested on this fork |
| AMD RDNA 1 (RX 5000 series) | Compatibility target; not tested |
| AMD Polaris / Vega | Unverified; hardware and driver limitations may apply |
| NVIDIA RTX / newer AMD GPUs with mesh shaders | Inherited native rendering path; not validated here |
| Intel GPUs | Not tested |

Native mesh shader support is **not required for the experimental fallback path**. On **Windows 10**, an Agility SDK `D3D12\D3D12Core.dll` beside `victory.exe` is dynamically detected and activated at startup (`D3D12SDKVersion` updated before `d3d12.dll` delay-load). Shader model support, wave operations, resource binding, memory capacity and driver capabilities still matter.

## Current development progress

- **Single-pass corner mesh & Zero-GS barycentrics**: Replaced two-step compute mesh expansion + Geometry Shaders for eligible mesh shaders with single-pass corner `vs_6_6` vertex pulling (`VICTORY_MESH_CORNER`, default on, `VMC1` disk cache, `682/683` / `99.85%` coverage) plus hardware-interpolated Zero-GS `Mode::NoGs` barycentric lowering (`VICTORY_BARYCENTRICS_NO_GS`, default on; `0` Geometry Shaders used across tested scenes, with automatic `mesh-expansion` and `triangle_inputs_gs` fallbacks).
- **Barriers & indirect execution**: Stage-scoped Enhanced Global Barriers via `ID3D12GraphicsCommandList7::Barrier` (`VICTORY_ENHANCED_BARRIERS`, default on when `D3D12_OPTIONS12::EnhancedBarriersSupported`) and direct `ExecuteIndirect` for verified bounded compute shaders (`VICTORY_INDIRECT_DIRECT_BOUNDED`, default on), alongside eight-source indirect argument batching and `MESH_EXPAND_FAST_BIND`.
- **CPU, streaming & memory**: `TextureQueue::due` anti-starvation (reserving upload slots for unloaded textures), `HostList::used_pipeline` lock bypass when DRED is off, upload buffer pooling (`SPARE_UPLOADS`), non-blocking `DiffersRing` readback, `texback` `RwLock` + buffer pooling, `OPT_VIEW_MIRROR`, `FAST_HEAP_TABLES`, `OPT_RELEASE_HELD`, `FIXED = 256` + `EdgeCtx`/`Op::Select` shader IR folding, and serialized `ID3D12PipelineLibrary1` / `ID3D12RootSignature` misses.
- **8 GiB VRAM & Windows 10 runtime**: Tightened critical VRAM eviction thresholds (`91% / < 600 MiB`, `1536 MiB` target-room reserve on `<= 8 GiB` cards), dynamic exe-local Agility SDK activation (`.\D3D12\D3D12Core.dll`), explicit adapter-0 enumeration, and opt-in title GPU watchdog disarm (`VICTORY_NO_WATCHDOG=1`).
- **Image quality & upscaling**:
  - Fixed CSM cascade `C1`/`C2` shadow blackout by separating comparison static sampler `MaxLOD` in `dedup_static_sampler_max_lod`, eliminating Pascal sampler aliasing.
  - Fixed invisible/dim daytime in-game phone UI (`909d7b7af414d9e0` luminance curve `max(1/L, L^1.5/512)` — crisp and legible in direct sunlight).
  - **Upscaling (`VICTORY_HOST_UPSCALE`, default OFF)**: Runs the title's native FSR4 NewBE upscaler by default for clean, accurate motion reconstruction; retains an opt-in (`VICTORY_HOST_UPSCALE=1`) host 2-pass TAAU + RCAS chain (`upscale.rs`) with ray-based YCoCg AABB history clipping, motion-tightened variance box, velocity + luma-disocclusion alpha ramp, and softer RCAS (`0.12`).
  - Eliminated interior 1-px white fireflies (`Role::Particles` + specular UAV clamping), suppressed indoor sky-cyan reflection blowout, polished 16-px foliage sky-edge ambient silhouettes, fixed global 3D LUT banding (`0x14 -> 0x15`), and skipped 3 unbuilt-RT indirect dispatches when BVH is disabled.
- **DXIL & diagnostics**: Native high-word integer multiply lowering, programmatic PIX / GPU capture & `R9G9B9E5` / `DXGI_FORMAT_R16_TYPELESS` target decoding, and async Present worker tracking (`0` startup D3D12 error `538`).
- **Native Launcher (`deVIant Launcher`)**: Early-build Rust/egui launcher (UI and features not final) with runtime selection, Xbox Series S/X & named profiles, Shader Center precompilation/warming, save backups and diagnostics.

Selected runs report zero `nvlddmkm` and zero D3D12 errors, though this is not yet a guarantee of crash-free end-to-end gameplay or complete rendering fidelity.

## Known issues

- **Non-mesh compute dominance**: With timed GPU mesh cost reduced to `21.6 ms`, non-mesh compute (`dispatch 30.1 ms` + `indirect 26.4 ms`) and `alias copy` (`2.75 ms`) dominate the remaining `~15–18 ms` gap to 15 FPS on native `1280 × 720` exterior scenes.
- **Host TAAU motion artifacts (`VICTORY_HOST_UPSCALE=1`, now opt-in)**: Even after AABB/disocclusion refinements, the experimental host TAAU + RCAS chain produces heavy speckling/shimmering in motion compared to native FSR4 NewBE (`VICTORY_HOST_UPSCALE=0` / unset), so native FSR4 NewBE is now default (requiring `1920 × 1080` swap-chain output; `1280 × 720` triggers a division-by-zero in the title's FSR4 path).
- **First-visit shader compile stutters**: Turning into unseen views or opening the phone for the first time on a fresh cache can still trigger brief ~2 s pipeline-compile spikes until cached.
- **Non-RT interior floor reflection sheen**: On sunlit indoor wood floors facing windows, missed non-RT sky reflection rays can leave a light glossy haze (preserving clean water reflections).
- **Incomplete shader & RT coverage**: Certain `wave64` compute shaders, remaining `mesh-expansion` fallbacks (`0bd4d80ad23b106b`), and BVH/ray-tracing passes remain unsupported or disabled without `VICTORY_BVH_BUILDER=1`.
- **Other hardware & stability**: Lower-VRAM Pascal/AMD configurations (e.g. GTX 1060 6 GB, Vega 7) and non-Pascal architectures remain unverified by maintainers; occasional title access violations or third-party driver crashes may still occur.

## Build and run

### Requirements

- Windows x64 (Windows 10/11) with a Direct3D 12-compatible driver. On Windows 10, place a D3D12 Agility SDK `D3D12\D3D12Core.dll` next to `victory.exe` (dynamically detected and activated at startup).
- x86-64 CPU with AVX2, as required by the inherited runtime.
- Rust with Cargo and the MSVC toolchain (minimum Rust 1.88; prefer the repository's pinned toolchain).
- Visual Studio C++ Build Tools and a Windows SDK.
- A complete, legally obtained and compatible Xbox Series title dump supplied by the user. No game executable, assets or pre-generated shaders are distributed in this repository.
- Sufficient memory and disk space for local shader caches and runtime data outside the repository.

### Build from source (CLI)

Open PowerShell in the repository root:

```powershell
# Development / diagnostic build (profile used for local GTX 1070 benchmarks)
cargo build --locked --profile diag -p victory --features diagnostics

# Standard release build
cargo build --release --locked -p victory
```

Binaries are written to `target\diag\victory.exe` and `target\release\victory.exe`. Internal crate and binary names remain `victory` for compatibility with upstream.

### Start directly with the Series S profile

Use a clean PowerShell session so old environment variables do not linger. Replace example paths with your own and keep title files, caches and saves outside the repository.

```powershell
$env:VICTORY_GAME_DIR  = 'D:\MyTitleDump'
$env:VICTORY_CACHE_DIR = "$env:LOCALAPPDATA\DeVIant\cache"
$env:VICTORY_DATA_DIR  = "$env:LOCALAPPDATA\DeVIant\data"
$env:VICTORY_D3D12_WARP = '0'

.\target\diag\victory.exe run "$env:VICTORY_GAME_DIR\game_scarlett_master.exe" --console series-s --execute
```

For the release executable, replace `target\diag` with `target\release`. Hardware rendering is the default when `VICTORY_D3D12_WARP` is `0` or unset. Back up saves and test with copies.

**Important:** `run` defaults to `series-x` if `--console` is omitted. Always specify `--console series-s` when reproducing GTX 1070 results, and pass `--execute` to start the title.

### Optional configuration file

Instead of environment variables, create an untracked `victory.toml` in the repository root (or point `VICTORY_CONFIG` to an external file):

```toml
[paths]
game_dir = 'D:\MyTitleDump'
cache_dir = 'D:\DeVIantRuntime\cache'
data_dir = 'D:\DeVIantRuntime\data'
```

Environment variables override `victory.toml`. Keep `data_dir` intact when clearing shader caches (`cache_dir`). Verify resolved paths with:

```powershell
.\target\diag\victory.exe config
```

### deVIant Launcher (Early build, not stable for everyone)

> **Work in progress:** `deVIant Launcher` is an early experimental build and is **not yet stable on every setup**. Its layout, UX and feature set are far from final and may change significantly. For the most reliable results today, prefer the direct `victory.exe` CLI workflow above.

The launcher currently provides early **Play**, **Game Setup**, **Shaders** and **Settings** screens (Series S/X profiles, save backups and shader preparation):

```powershell
cargo build --locked --release -p victory -p deviant-launcher
.\target\release\deviant-launcher.exe
```

See [the launcher guide](docs/deviant-launcher.md) and [the acceptance notes](docs/launcher-rework.md) for current notes.

### Inherited launch scripts

`Play-VIctory.cmd pareto-residency` and `scripts/play.ps1` apply upstream RTX-oriented overrides or skip explicit Series S defaults. Use the direct `victory.exe run ... --console series-s --execute` command above for clean GTX 1070 runs.

## Command-line reference

Implemented in `apps/victory/src/main.rs` (pass `--help` for full flags):

| Command | Purpose |
| --- | --- |
| `victory run <exe> --console series-s --execute` | Start the title with the Series S profile |
| `victory run <exe>` | Prepare, map and bind an executable without starting it |
| `victory config` | Display resolved configuration and path checks |
| `victory inspect <file> --imports --exports` | Inspect a PE image and its imports/exports |
| `victory census [paths...] --missing` | Report imported functions and runtime coverage |
| `victory lib-exports <lib> --list` | List import-library exports |
| `victory shader-info <paths...> --verbose` | Inspect shader container metadata |
| `victory translate <paths...> --list` | Translate shaders and report unsupported programs |
| `victory shaders <paths...>` | Precompile discoverable shaders into the local cache |
| `victory warm --used` | Warm previously used host pipelines |
| `victory cache-info` | Report the configured D3D12 host's shader translation identity |
| `victory replay <folder> --loops 5 --timing detailed` | Replay a local GPU capture (diagnostics only) |

Example shader preparation and warming workflow:

```powershell
.\target\diag\victory.exe shaders "$env:VICTORY_GAME_DIR"
.\target\diag\victory.exe warm --used
```

Shader precompilation does not force unsupported programs to validate. Pipeline warming uses records written when `VICTORY_PIPELINE_BOOK=1` is enabled during gameplay. See [the inherited command reference](docs/README-fxceless.md) and [replay documentation](docs/replay.md) for advanced workflows.

### Selected environment variables

Start with defaults (`0` overrides) and toggle one variable at a time when bisecting issues or testing regressions.

| Variable | Meaning |
| --- | --- |
| `VICTORY_GAME_DIR` | Path to the user's own title files |
| `VICTORY_CACHE_DIR` | Derived shader/asset cache location |
| `VICTORY_DATA_DIR` | Persistent runtime data and saves |
| `VICTORY_CONFIG` | Explicit configuration-file path |
| `VICTORY_LOG=warn` | Reduce logging verbosity |
| `VICTORY_D3D12_WARP` | `0` for hardware adapter (default); `1` for WARP software adapter (diagnostics only) |
| `VICTORY_LIBRARY_LOCK=0` | Disable `ID3D12PipelineLibrary1` synchronization lock (diagnostics/A/B only; default enabled) |
| `VICTORY_ROOT_SIGNATURE_CACHE=0` | Bypass the host `ID3D12RootSignature` deduplication cache (default enabled) |
| `VICTORY_KEEP_POINT_MIP=1` | Keep original point-mip static sampler filter `0x14` instead of bilinear mip upgrade `0x15` (LUT banding A/B) |
| `VICTORY_ACTIVATE_RAYS=0` | Skip `CS_ScreenProbes_ActivateRays` without BVH for A/B comparison |
| `VICTORY_CARD_ROOM_FOR_TARGETS_MB` | Override target-room VRAM reserve (MiB) used by residency eviction (`1536` default on `<= 8 GiB` cards) |
| `VICTORY_OPT_VIEW_MIRROR=0` | Disable placed/view mirror CPU fast path for A/B testing |
| `VICTORY_FAST_HEAP_TABLES=0` | Disable fast heap-table descriptor path for A/B testing |
| `VICTORY_OPT_RELEASE_HELD=0` | Disable fast release-held optimization for A/B testing |
| `VICTORY_MESH_CORNER=0` | Disable single-pass corner `vs_6_6` mesh lowering and fall back to compute mesh expansion (default enabled) |
| `VICTORY_BARYCENTRICS_NO_GS=0` | Disable hardware-interpolated Zero-GS barycentrics and fall back to Geometry Shader emulation (default enabled) |
| `VICTORY_ENHANCED_BARRIERS=0` | Disable stage-scoped Enhanced Global Barriers (`ID3D12GraphicsCommandList7::Barrier`) (default enabled when supported) |
| `VICTORY_INDIRECT_DIRECT_BOUNDED=0` | Disable direct `ExecuteIndirect` fast path for verified bounded compute dispatches (default enabled) |
| `VICTORY_RT_RESOLVE=1` | Re-enable skipped unbuilt-RT resolve/indirect compute shaders when BVH is disabled (default skipped) |
| `VICTORY_NO_WATCHDOG=1` | Opt-in disarm of title GPU watchdog sites (useful under `VICTORY_D3D12_DEBUG=1` slowdowns; default off) |
| `VICTORY_HOST_UPSCALE=1` | Enable experimental host 2-pass TAAU + RCAS upscaler instead of title's native FSR4 NewBE (default disabled for cleaner motion image quality) |
| `VICTORY_HOST_UPSCALE_SHARP` | RCAS sharpening strength (`0..1`, default `0.12`) when `VICTORY_HOST_UPSCALE=1` |
| `VICTORY_MESH_EXPAND_FAST_BIND=0` | Disable mesh-expansion fast-bind deduplication for A/B testing |
| `VICTORY_MESH_EXPANSION=0` | Disable portable mesh expansion (diagnostic only) |
| `VICTORY_MESH_BATCH=0` | Disable mesh batching for A/B testing |
| `VICTORY_INDIRECT_BATCH=0` | Disable indirect batching for A/B testing |
| `VICTORY_MESH_TEST=skip` | Skip mesh draws/expansion for non-mesh frame-time isolation (diagnostics only) |
| `VICTORY_SKIP_PIPELINES` | Comma-separated pipeline hashes to skip for visual bisection (diagnostics only) |
| `VICTORY_ASYNC_SUBMIT=1` | Opt into preparing submissions on a worker (improves some indoor runs; regressed exterior street runs) |
| `VICTORY_JOIN_PARTS=8` | Allow up to eight submission parts to share preparation on the async path |
| `VICTORY_AMBIENT=0.6` | Set the ambient fallback estimate strength |
| `VICTORY_PIPELINE_BOOK=1` | Record used pipelines for `victory warm --used` |
| `VICTORY_D3D12_DEBUG=1` | Enable D3D12 Debug Layer (diagnostics build) |
| `VICTORY_D3D12_DRED=light` | Lightweight device-removed diagnostics (diagnostics build) |
| `VICTORY_GPU_TIMING=1` | GPU command/list timing (diagnostics build; alters execution timing) |

Do not enable Debug Layer, captures or `VICTORY_GPU_TIMING=1` for FPS benchmarks.

## Roadmap

- [x] Establish an experimental hardware-rendered path on GTX 1070.
- [x] Add portable triangle-strip handling and validate it on Pascal.
- [x] Improve indirect batching, mesh-expansion batching and resource synchronization.
- [x] Rework `deVIant Launcher` with profile, shader warming and save-backup workflows.
- [x] Add opt-in host 2-pass TAAU + RCAS upscaling (`VICTORY_HOST_UPSCALE=1`), keep native FSR4 NewBE as default, and resolve global 3D LUT banding and screen-probe rainbow artifacts.
- [x] Port CPU command-recording fast paths, add root-signature/pipeline-library thread safety, 8 GiB VRAM pressure controls, Windows 10 Agility SDK activation, and texture-queue anti-starvation.
- [x] Land single-pass corner `vs_6_6` mesh lowering, Zero-GS hardware-interpolated barycentrics, stage-scoped Enhanced Barriers, and bounded compute `ExecuteIndirect`.
- [x] Fix CSM `C1`/`C2` shadow blackout, interior 1-px fireflies, indoor sky-cyan blowout, daytime phone UI legibility, and restore native FSR4 NewBE as default upscaler for clean motion image quality.
- [ ] Cut remaining non-mesh compute/copy overhead (`dispatch`/`indirect` `56.5 ms`, `Wave64` lowering, `alias copy` `2.75 ms`, and opt-in `VICTORY_SKIP_SHADOW_MESH=far`) toward **15+ FPS** on native exterior scenes.
- [ ] Address remaining sunlit indoor non-RT wood-floor reflection sheen, first-visit compile hitches, and complete missing `wave64` / RT shader paths.
- [ ] Reach **15–20+ FPS** in real gameplay on GTX 1070, evaluate official AMD FSR 3.1 Super Resolution (as an alternative to heavy FSR4 NewBE / unstable host TAAU), and validate RDNA 1 / lower-VRAM GPUs.

## Contributing and reporting results

Reports from different GPU architectures are welcome. Include the GPU and VRAM, CPU, RAM, OS build, driver version, commit/build profile, console profile, generic scene description and resolution, median frame time, FPS, run duration, whether caches were warm and any non-default environment overrides.

Before committing or submitting changes, run the workspace gates:

```powershell
cargo build --locked --profile diag -p victory --features diagnostics
cargo check --locked -p victory --no-default-features
cargo clippy --workspace --locked --all-targets --all-features -- -D warnings
cargo test --workspace --locked
cargo xtask policy
```

Install the asset-policy pre-commit hook with `cargo xtask install-hooks`. Never attach proprietary game files, extracted shaders, dumps, raw diagnostic logs or gameplay screenshots to issues or PRs; see [asset policy](docs/asset-policy.md).

## Project structure

| Directory | Role |
| --- | --- |
| `apps/victory` | CLI and runtime entry point |
| `apps/deviant-launcher` | Native Rust/egui launcher, profiles, Shader Center and diagnostics |
| `crates/victory-gpu` | D3D12 backend, resource/VRAM management and portable rendering fallback |
| `crates/victory-shader` | GFX10-to-DXIL shader translation and portable mesh expansion |
| `crates/victory-hle` | Console runtime services and API compatibility |
| `crates/victory-loader`, `victory-pe` | Native executable loading and PE inspection |
| `crates/victory-formats`, `victory-pipeline`, `victory-game` | Format support and local asset/cache processing |
| `crates/victory-core` | Configuration, logging and asset policy |
| `xtask` | Repository maintenance and policy checks |
| `docs` | Architecture, launcher and technical documentation |

See [architecture](docs/architecture.md), [technical findings](docs/findings.md), [bug journal](docs/bug-journal.md) and [asset policy](docs/asset-policy.md).

## Credits

DeVIant builds on the work of the VIctory community. Upstream attributions are preserved below; their work is not claimed as original to DeVIant.

- [Marvisak / VIctory](https://github.com/Marvisak/VIctory) — original compatibility layer, loader, runtime, D3D12 backend and shader recompiler.
- [fxceless / victory-fork](https://github.com/fxceless/victory-fork) — upstream fork and incorporated contributions.
- [avatarmanz / VIctory-7900XTX](https://github.com/avatarmanz/VIctory-7900XTX) — inherited AMD optimization work and documentation.
- [codec-d / cool_fox](https://github.com/codec-d/cool_fox) — inherited development tree; repository availability may vary.
- [DexNom / VIctory](https://github.com/DexNom/VIctory) — ray-tracing fixes, cube gradients and sparse textures.
- [Belobug / VIctory-Belobug-AMD](https://github.com/Belobug/VIctory-Belobug-AMD) — ambient lighting and pipeline work, including contributions by romainhedouin.
- CNF Larp (`gamingwithhomie/larp`, GPL-3.0-or-later) — CPU command-recording, view-mirror, descriptor, `EdgeCtx`/`Op::Select` shader IR, and `BOUNDED_COMPUTE` indirect patterns adapted for DeVIant.
- `cicicitroen/pascal-gtx10` (GPL-3.0-or-later) — daytime phone luminance curve (`909d7b7af414d9e0`), Zero-GS hardware-interpolated barycentrics approach, and unbuilt-RT indirect skip observations.
- `trustno1-coder/VIctory-NVIDIA` (GPL-3.0-or-later) — opt-in title GPU watchdog disarm patterns.
- [FQY55kai / ZJOU-VICTORY](https://github.com/FQY55kai/ZJOU-VICTORY), [myokex / victory-amd](https://github.com/myokex/victory-amd), Geckomacabre, cxy0072019-sketch, Spexivus, joroyt, tightfall, Joshua Odom, and other upstream contributors.
- [XCL](https://github.com/ivall/xcl) — referenced by upstream for comparative research; the inherited README states no XCL code was incorporated.

## License and asset policy

The project source is licensed under **GPL-3.0-or-later**, following VIctory. See [LICENSE](LICENSE). The inherited [asset policy](docs/asset-policy.md) documents a specific BCPack constant-table exception not covered by the project's license. That exception is not a grant of redistribution rights; review its provenance and legal status before distribution.

The project is independent and is not affiliated with or endorsed by the title's developer, publisher, Microsoft, NVIDIA or AMD. It does not provide a copy of any commercial title. Users must supply their own legally obtained compatible files, and are responsible for applicable rights and license terms.
