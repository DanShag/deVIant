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
| Scene / output | 1280 × 720 scene targets observed; host 2-pass TAAU + RCAS upscale to 1920 × 1080 swap chain |
| Frame generation | None added by DeVIant |
| FSR 3.1 | Not integrated (host 2-pass TAAU + RCAS chain currently active) |

### GTX 1070 benchmarks

Local development measurements on the system above using `diag` builds (`--profile diag --features diagnostics`, Debug Layer, capture and `VICTORY_GPU_TIMING` disabled), the Series S profile, hardware rendering, and the default graphics path unless noted. These are single-machine engineering measurements rather than minimum performance guarantees.

| Date / build or run | Scene / configuration | Run duration | Median frame time | FPS equivalent |
| --- | --- | ---: | ---: | ---: |
| Dec 7 / `ee980e4` | Interior apartment — defaults, warm cache (desktop capture active) | 225 s | 80.51 ms | 12.42 |
| Dec 7 / `ee980e4` | Exterior house / porch (`[75–120 s]`) — defaults, warm cache (desktop capture active) | 190 s | 95.58 ms | 10.46 |
| Dec 7 / `ee980e4` | Exterior deck / movement (`[120–190 s]`) — defaults, warm cache (desktop capture active) | 190 s | 97.77 ms | 10.23 |
| Dec 6 / `43b7e9c` | Exterior house / porch (`[75–120 s]`) — defaults, clean desktop | 195 s | 88.25–89.19 ms | 11.21–11.33 |
| Dec 6 / `43b7e9c` | Exterior street view — defaults, prior to 8 GiB VRAM tuning | 195 s | 111.55–113.44 ms | 8.82–8.96 |
| Dec 2 / `d21a588` | Interior prologue — defaults (s. 190–240: p95 `169.90 ms`, 4 intervals > 200 ms) | 245 s | 119.81 ms | 8.35 |
| Dec 2 / `d21a588` | Interior prologue — `VICTORY_ASYNC_SUBMIT=1` + `VICTORY_JOIN_PARTS=8` (s. 190–240: p95 `149.88 ms`, 0 > 200 ms) | 245 s | 110.97 ms | 9.01 |
| Nov 27 / `134300` | Interior prologue — Phase E baseline | Not recorded | 119.05 ms | 8.40 |
| Nov 27 / `144912` | Interior prologue — eight-source indirect batching | 245 s | 101.70 ms | 9.83 |
| Nov 27 / `153707` | Interior prologue — Phase F reference | 245 s | 100.30 ms | 9.97 |
| Nov 27 / `153133` | House / deck / phone | 110 s | 147.05 ms | 6.80 |
| Nov 27 / `153333` | Free-roam save — earlier run | 205 s | 99.10 ms | 10.09 |
| Nov 27 / `192854` | Free-roam save — triangle-strip candidate, reached street | 205 s | 145.85 ms | 6.86 |
| Nov 27 / `194334` | Free-roam save — submission-wait reference | 155 s | 148.55 ms | 6.73 |
| Nov 28 / `060008` | Free-roam save — mirrored placed fills | 155 s | 120.15 ms | 8.32 |
| Nov 28 / `062756` | Interior prologue — default-path check | 245 s | 120.05 ms | 8.33 |

Measurement notes:
- **Current stability (`ee980e4`)**: The Dec 7 verification suite ran while desktop capture was active (adding GPU/display overhead compared with the clean-desktop `43b7e9c` porch run). Across 5 consecutive exterior runs plus warm interior verification, runs completed with peak DXGI usage of `5910–6069 MiB`, `0` LUT banding regressions, `0` refused passes and `0` D3D12 or NVIDIA driver errors.
- **Frame-time breakdown (`43b7e9c`)**: Wall-clock ablation with mesh work disabled (`VICTORY_MESH_TEST=skip`) measured `62.5–68.1 ms` on the porch and `75.9–79.9 ms` on the street versus `111.6–113.4 ms` with full meshes — showing that roughly **68%** of exterior frame time is non-mesh work (CPU recording plus non-mesh compute/copy passes) and roughly **32%** is portable mesh expansion.
- **Async submission trade-off**: While `VICTORY_ASYNC_SUBMIT=1` improved Dec 2 indoor prologue tail pacing (median draw counts differed: `5,042` vs `4,449`), testing on `43b7e9c` regressed the exterior street scene to `123.10–130.30 ms` with higher wait time and VRAM usage. Async submission therefore remains opt-in (`0` by default).

### Performance targets

Current warm interior and exterior porch/deck scenes reach **10–12 FPS** on the GTX 1070 with default settings. The active milestones are:

1. **Sustained 10–15 FPS** across exterior movement and street traversal on 8 GiB Pascal without VRAM-pressure spikes.
2. **15 FPS**, then **20+ FPS** with accurate rendering by cutting the remaining ~68% non-mesh CPU/compute/copy overhead and batching mesh expansion further.

## Hardware compatibility

| GPU family | Status |
| --- | --- |
| NVIDIA Pascal (GTX 10 series) | GTX 1070 primary target (10–12 FPS in current interior/porch scenes); GTX 1080 Ti (community report) ~7.8 FPS median in earlier builds with artifacts; other models unverified |
| NVIDIA Maxwell (GTX 900 series) / Turing (GTX 16 series) | Not tested on this fork |
| AMD RDNA 1 (RX 5000 series) | Compatibility target; not tested |
| AMD Polaris / Vega | Unverified; hardware and driver limitations may apply |
| NVIDIA RTX / newer AMD GPUs with mesh shaders | Inherited native rendering path; not validated here |
| Intel GPUs | Not tested |

Native mesh shader support is **not required for the experimental fallback path**. This does not guarantee that every GPU with Direct3D 12 support can run it. Shader model support, wave operations, resource binding, memory capacity and driver capabilities still matter.

## Current development progress

- **Portable mesh pipeline**: Portable mesh expansion, indirect rendering and validated triangle-strip barycentric rasterization on hardware without native mesh shaders (`64/64` sampled pixels matched an equivalent triangle list).
- **Mesh & indirect batching**: Coalesced packed mesh-raster `ExecuteIndirect` runs, unified expanded mesh batches, grouped mesh-expansion dispatches, eight-source indirect argument batching, and mesh-expansion fast-bind deduplication (`VICTORY_MESH_EXPAND_FAST_BIND`).
- **CPU recording & synchronization fast paths**: Ported CPU command-list recording, `OPT_VIEW_MIRROR`, `FAST_HEAP_TABLES`, and `OPT_RELEASE_HELD` fast paths, reduced `card_steps` planning locks/allocations, and serialized `ID3D12PipelineLibrary1` calls and `ID3D12RootSignature` cache misses (`VICTORY_LIBRARY_LOCK`, `VICTORY_ROOT_SIGNATURE_CACHE`).
- **8 GiB VRAM residency management**: Tightened critical VRAM eviction thresholds (`91% / < 600 MiB` critical, `500 ms` sweep, `1536 MiB` target-room reserve on `<= 8 GiB` adapters) and gated texture prefetch under memory pressure.
- **Image quality & upscaling**:
  - Replaced the broken FSR4 NewBE chain with a host 2-pass TAAU + RCAS upscale chain (`1280 × 720 -> 1920 × 1080`) and retained `GUARD_BR` shader optimization in the Performance preset.
  - Eliminated global 3D LUT quantization / JPEG-like sky and wall banding by upgrading point-mip bilinear static samplers (`0x14 -> 0x15`) while preventing deduplication collisions between identical high-LOD (`>= 12.0`) static samplers.
  - Kept `CS_ScreenProbes_ActivateRays` active without BVH, resolving rainbow bands on blinds, foliage and skin/surface lighting.
  - Corrected missing water tiles near the player, ambient indoor lighting fallback, unused depth-SRV binding, and close-range hair/beard rendering in tested scenes.
- **DXIL & diagnostics**: Native high-word integer multiply lowering (`19,024 / 19,125` recorded Wave32 shaders validated), programmatic PIX / GPU capture & `R9G9B9E5` (`DXGI_FORMAT_R32_UINT`) RGB dump decoding, and async Present worker state tracking (eliminating startup D3D12 error `538`).
- **Native Launcher (`deVIant Launcher`)**: Early-build Rust/egui launcher (UI and features not final) with runtime selection, Xbox Series S/X & named profiles, Shader Center precompilation/warming, save backups and diagnostics.

Selected runs report zero `nvlddmkm` and zero D3D12 errors, though this is not yet a guarantee of crash-free end-to-end gameplay or complete rendering fidelity.

## Known issues

- **Non-mesh frame-time dominance**: Roughly 68% of exterior frame time remains outside mesh expansion (CPU recording + non-mesh compute/copy passes), and roughly 32% is mesh expansion.
- **Exterior movement spikes**: Free-roam street transitions can still push 8 GiB VRAM usage high enough to cause periodic frame-time spikes and streaming delays.
- **Interior 1-px fireflies**: Isolated single-pixel bright spikes remain on some dark indoor surfaces (localized to pre-tonemap GI/probe compute targets).
- **Incomplete shader & RT coverage**: Certain mesh-pixel signatures, wave64 compute shaders and BVH/ray-tracing passes remain unsupported or skipped on GTX 1070.
- **Remaining visual artifacts**: Rectangular patches on distant water, intermittent close-range hair/reflection/skin edge cases, occasional indoor lighting smears, brief window-frame geometry dropouts and first-open blank screen on the in-game phone (often recovers on reopen).
- **Stability & replay fidelity**: Occasional title access violations or D3D12 device/command-list failures; local frame capture/replay may omit GPU addresses, descriptors or barriers.

## Build and run

### Requirements

- Windows x64 (Windows 10/11) with a Direct3D 12-compatible driver.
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
| `VICTORY_D3D12_DEBUG=1` | Enable D3D12 Debug Layer (diagnostics build; Windows 11 only under the Agility runtime — see note) |
| `VICTORY_D3D12_DRED=light` | Lightweight device-removed diagnostics (diagnostics build; also works on Windows 10) |

> **Windows 10 + Agility note:** on Windows 10 (19045), `D3D12GetDebugInterface` fails with `0x887A002D` while the Agility
> runtime is active, and `d3d12SDKLayers.dll` is never loaded (probe evidence: the failure occurs with no device created,
> after a device is created, and with a deliberately corrupt layers file — the loader never attempts the app-local layers;
> `ID3D12DeviceRemovedExtendedDataSettings` attaches from the same call). On Windows 10, DRED is the practical witness.
> The Debug Layer verifies clean on Windows 11.
| `VICTORY_GPU_TIMING=1` | GPU command/list timing (diagnostics build; alters execution timing) |

Do not enable Debug Layer, captures or `VICTORY_GPU_TIMING=1` for FPS benchmarks.

## Roadmap

- [x] Establish an experimental hardware-rendered path on GTX 1070.
- [x] Add portable triangle-strip handling and validate it on Pascal.
- [x] Improve indirect batching, mesh-expansion batching and resource synchronization.
- [x] Rework `deVIant Launcher` with profile, shader warming and save-backup workflows.
- [x] Replace FSR4 NewBE chain with host 2-pass TAAU + RCAS upscaling and resolve global 3D LUT banding and screen-probe rainbow artifacts.
- [x] Port CPU command-recording fast paths and add root-signature/pipeline-library thread safety plus 8 GiB VRAM pressure controls.
- [ ] Cut remaining ~68% non-mesh CPU/compute/copy overhead (`OPT_LIST_REUSE`, `OPT_COPY_BATCH`, `bitcode` optimizations and heavy compute profiling).
- [ ] Stabilize VRAM and frame pacing during exterior street/movement traversal toward sustained **10–15 FPS** on 8 GiB Pascal.
- [ ] Batch remaining `MeshExpand` dispatches via `ExecuteIndirect` (`cb0` + root-view coalescing).
- [ ] Bisect and eliminate pre-tonemap 1-px interior fireflies, complete missing wave64/mesh-pixel/RT shader paths and evaluate official AMD FSR 3.1 Super Resolution.
- [ ] Reach **15–20+ FPS** in real gameplay on GTX 1070 and validate RDNA 1 and additional GPU families.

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
- CNF Larp (GPL-3.0-or-later) — CPU command-recording, view-mirror and descriptor fast-path patterns adapted for DeVIant.
- [FQY55kai / ZJOU-VICTORY](https://github.com/FQY55kai/ZJOU-VICTORY), [myokex / victory-amd](https://github.com/myokex/victory-amd), Geckomacabre, cxy0072019-sketch, Spexivus, joroyt, tightfall, Joshua Odom, and other upstream contributors.
- [XCL](https://github.com/ivall/xcl) — referenced by upstream for comparative research; the inherited README states no XCL code was incorporated.

## License and asset policy

The project source is licensed under **GPL-3.0-or-later**, following VIctory. See [LICENSE](LICENSE). The inherited [asset policy](docs/asset-policy.md) documents a specific BCPack constant-table exception not covered by the project's license. That exception is not a grant of redistribution rights; review its provenance and legal status before distribution.

The project is independent and is not affiliated with or endorsed by the title's developer, publisher, Microsoft, NVIDIA or AMD. It does not provide a copy of any commercial title. Users must supply their own legally obtained compatible files, and are responsible for applicable rights and license terms.
