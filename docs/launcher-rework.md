# deVIant Launcher architecture and acceptance

## Process contract

Play builds the same Windows process specification used to generate the
PowerShell 7 reproduction. The specification covers the binary, argv,
environment and working directory. Storage validation uses canonical
paths for safety, while runtime arguments, TOML and overrides use ordinary
absolute DOS or UNC paths. Generated runtime TOML files are addressed by
the contents of their path configuration, so editing paths does not change
previously copied launch commands. The launcher filters inherited
`VICTORY_*`, `RUST_LOG` and `RUST_BACKTRACE` variables.

The earlier path regression reproduced title breakpoint `0x80000003` at
RVA `0x3e42541` with verbatim paths on the same Diag runtime. The ordinary
path run passed that point with the same initial save and cache contents.
The file request behind that breakpoint remains unknown.

## Interface and profiles

Play, Game Setup, Shaders and Settings share a centered top bar. The
original palm banner appears on Play. Other pages use the same graphite
palette, small radii, thin separators and magenta primary and selection
states. Settings groups general preferences, storage, hardware, updates
and access to Developer Mode. Diagnostics and Developer Tools remain
accessible from the hardware footer.

One atomic profile library records the active name, named launch
configurations and a previous configuration. Each profile carries the
runtime, console, preset, overrides, optional argv and preparation
preference. Game package, cache, persistent data and logs are shared
locations. The first run with the new launcher migrates the former
`launcher.toml` when present. Profile TOML export is local and can contain
a runtime path. Public reports use structured fields and omit local paths
and raw logs. Last known good is a separately confirmed gameplay snapshot.

The runtime manager prefers optimized candidates. The executable's
`build-info` provides version, commit, diagnostic capability and
`debug_assertions` where available. Directory names are hints for old
binaries. Debug is available in Developer Mode. The workspace `dev`
profile optimizes external dependencies at level 2. Workspace code uses
the normal dev defaults. `diag` inherits `release` and the diagnostics
feature adds instrumentation options. Warm translations cannot remove the
CPU cost of unoptimized texture preparation or command recording.

## Shader and pipeline preparation

Precompile, warm and launch use the same configured paths and effective
runtime environment. The launcher holds its operation locks across
the entire sequence. `victory shaders` initializes the same D3D12 host
used at runtime. `cache-info` returns the runtime's existing translation
identity, which includes translator sources and encoding, translation
settings, wave width, descriptor heap limits and effective floating-point
mode. The preparation record combines it with the package directory and
title executable content identity. It shares a report across compatible
Release and Diag binaries. A shader package updated in place without
changing the executable calls for a manual scan.

Shader summaries count successes and refusals among recognized inputs.
A separate variant handles barycentric triangle inputs when requested by
a pipeline. Mesh expansion and native mesh selection affect pipeline
construction. The launcher delegates both to the runtime. Shader entries
are content-addressed. The host PSO library additionally keys the full
host descriptor and validates compatibility with the current driver.
`victory warm --used` replays only the used keys found in the Pipeline
Book. It retains the runtime's translation/driver fingerprint and uses
the driver's cache. Its result has separate successful, refused and failed
worker counts. A successful scan, warm command or library open does not
enumerate all pipelines that future gameplay will need.

## GTX 1070 log review

Both preparation logs report 25,758 cached programs and 227 refusals
in 64 s and 76 s respectively. The refusals include 198 unsupported
container layouts, 24 Wave64 cases and five descriptor-read cases.

| Run | Console | Last logged shader hits / misses | Wave64 cases of interest |
| --- | --- | --- | --- |
| `Tf7HIX` | Series X | 38 / 2 | `02384a60fda6f2d0` |
| `6ImduF` | Series S | 817 / 0 | `02384a60fda6f2d0` |
| `plQyIv` | Series S | 1,935 / 0 | Both |
| `kNJLHs` | Series S | 2,005 / 0 | Both |

The reported Diag run `plQyIv` has several late 7.7–9.5 FPS report windows
and slower intervals. `kNJLHs` reports 0.8–2.0 FPS in its last six
windows, with 464–1,122 ms/frame in host preparation and no pipelines
marked as still being made. These are report windows, with different
scene progress. The count of shader cache misses measures actual
translations and excludes refusals that produce no shader.

`emit/mod.rs` refuses a remaining Wave64 program on a Wave32 host.
`draw.rs` drops a dispatch without a host pipeline before the ambient
hook. The fallback runs after recognized lighting dispatches with a
usable root binding and supported surface. The first eight ambient
messages in the Series S runs list Radiance/Reflection at 640×360
and Resolve at 1280×720. The Series X run logs eight Radiance events
at 1280×720. This trace is a sample of the first eight invocations,
so it cannot establish that the other Series X roles were absent.
`02384a60fda6f2d0` also refuses on the earlier Series X run. Targeted
`translate --validate --list --jobs 1` on the two local containers with
OPT=127 validates 2/2 on Wave64 and emits 0/2 on Wave32 with the expected
two refusals. Both invocations exit 0.
The role sample and cache-hit counts cannot establish the cause of the
reported brightness loss. The colored blinds are reproducible in a direct
runtime launch. Their diagnosis belongs to the renderer workstream.

## Matched process arguments on hardware

Windows 11, Ryzen 7 5700X, GTX 1070 8 GiB (582.78), 32 GB RAM,
Series S, hardware D3D12, `VICTORY_SHADER_OPT=127`. The optimized
Diag runtime SHA-256 begins `8D26501CFC8F2324`. The title image is
120,181,760 bytes, reports no file version and has BLAKE3 beginning
`b99f876b74d4a77f`. Each run started with an independent copy of the
same save and warm cache at the same absolute paths. The PowerShell
process specification was copied from the launch menu. Both runs
reached the exterior with the default graphics passes. The harness
stopped both at the time limit.

| Entry point | Present tokens | p50 / p95, ms | Shader hits / misses | PSOs made / loaded / started early |
| --- | ---: | ---: | ---: | ---: |
| New launcher | 2,420 | 110.16 / 204.89 | 2,228 / 5 | 8 / 2,432 / 1,785 |
| PowerShell | 2,329 | 108.37 / 178.16 | 2,232 / 12 | 44 / 2,459 / 1,789 |

Timing uses consecutive Present intervals 130–180 s after the first
token. The last three summary windows dropped 241–290 calls/frame
without a host pipeline in the GUI run and 241–254 in PowerShell.
Both log the same first-eight ambient role distribution and just
the `02384a60fda6f2d0` Wave64 refusal in this scene. Camera and cinematic
state at Present 2048 differed. These paired launches verify the process
contract. Scene-matched visual and p95 parity remain unverified. The
minimized launcher used 1.53 CPU seconds over 170.49 s and approximately
86 MiB working set during the game.

Release and Diag built from the same translation sources produced
identical cache identities for OPT=127. Changing only to OPT=255 changed
the identity. This confirms compatibility detection for these two builds.
The three isolated direct controls reached 1,623 Present with a cold
application cache, 1,529 after shader translation alone, and 1,886 with
translation and recorded PSOs prepared. Their last reported shader
hits/misses were 0/38, 36/0 and 1,877/0. Those cumulative summaries
occurred at different Present tokens. The Windows driver cache remained
shared. Additional direct renderer runs stopped after the scope was
narrowed to launcher startup and cache behavior.


## Native UI and Shader Center measurement

The windows and all settings groups were inspected on the native app at
800 and 470 logical pixels wide. The narrow view was also checked at an
increased egui scale. Profile duplication, independent console edits,
restore, TOML export/import, the public report and the launch menu were
exercised in the isolated launcher home. Replacing the custom executable
at the same path triggered revalidation in 1.80 s and updated the runtime
label to Diagnostics. A copied public report had no absolute local paths.

The Shader Center ran the existing CLI with OPT=255 on GTX 1070 on a
cache populated by earlier work. It found 25,985 programs, reported 25,758
cached and 227 refused, and finished translation in 66.7 s. It then
processed 1,762 previously used pipeline records in 86 s. The driver
accepted 1,761, one had no host pipeline and no workers terminated.
Switching to the compatible Release runtime recovered the translation
report without running another full package scan.

On December 4 the final launcher started the optimized Diag build on
Series S with auto preparation enabled and the same OPT=255 shader cache.
The smoke check observed hardware D3D12 initialization, 1,202 Present
tokens, and a final shader summary of 1,877 hits and zero misses. The
launcher created one run log and started zero shader or pipeline
preparation jobs. The harness ended the session after this check.

A later minimized launcher instance had 11.38 MiB dedicated GPU memory
and 18.40 MiB shared GPU memory during a direct gameplay process. Its
working set was 128.07 MiB after exercising the UI screens, compared with
about 86 MiB in the initial GUI gameplay measurement.
