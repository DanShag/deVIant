use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, ensure};
use victory_gpu::capabilities::Hardware;

use crate::storage::{self, Console, Layout, Settings};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const LOG_LINES: usize = 600;
pub const WINDOW_LIMIT: &str = "VICTORY_WINDOW_MAX";
pub const WINDOW_LIMITS: &[&str] = &["1280x720", "1920x1080", "2560x1440"];
const LINE_BYTES: usize = 8192;
pub const COMMIT: Option<&str> = option_env!("DEVIANT_COMMIT");

pub struct OptionSpec {
    pub name: &'static str,
    pub default: &'static str,
    pub values: &'static [&'static str],
    pub en: &'static str,
    pub ru: &'static str,
    pub diagnostics: bool,
    pub experimental: bool,
}

pub const OPTIONS: &[OptionSpec] = &[
    OptionSpec {
        name: "VICTORY_KEYS",
        default: "off",
        values: &[],
        en: "Scripted title input for diagnostic reproductions, e.g. 2:Enter,4:Enter. The title receives these keys without requiring focus.",
        ru: "Сценарий ввода для воспроизведения, например 2:Enter,4:Enter. Игра получает эти клавиши даже без фокуса.",
        diagnostics: true,
        experimental: false,
    },
    OptionSpec {
        name: "VICTORY_LOG",
        default: "info",
        values: &["info,victory_gpu::frame=debug"],
        en: "Log frame timing events. Diagnostic logging increases local log size.",
        ru: "Пишет события таймингов кадров. Диагностический журнал занимает больше места.",
        diagnostics: true,
        experimental: false,
    },
    OptionSpec {
        name: "VICTORY_CAPTURE_FRAMES",
        default: "off",
        values: &[],
        en: "Save comma-separated Present numbers in deviant-frames under Logs. Replaces frames with the same number.",
        ru: "Снимки по номерам Present через запятую попадут в deviant-frames. Одноимённые снимки будут заменены.",
        diagnostics: true,
        experimental: false,
    },
    OptionSpec {
        name: WINDOW_LIMIT,
        default: "auto",
        values: WINDOW_LIMITS,
        en: "Cap the game window size. Internal render targets keep their size.",
        ru: "Ограничивает размер окна игры. Размер внутренних render targets сохраняется.",
        diagnostics: false,
        experimental: false,
    },
    OptionSpec {
        name: "VICTORY_MESH_EXPANSION",
        default: "auto",
        values: &["0"],
        en: "Disable mesh expansion. Draws requiring it can be lost.",
        ru: "Отключает разворачивание meshlet. Нуждающиеся в нём draw-вызовы могут пропасть.",
        diagnostics: false,
        experimental: false,
    },
    OptionSpec {
        name: "VICTORY_WAVE_WIDE",
        default: "auto",
        values: &["0", "1"],
        en: "Override mixed-wave lowering. Changes translation coverage and cache keys.",
        ru: "Переопределяет обработку смешанных волн. Меняет покрытие трансляции и ключи кэша.",
        diagnostics: false,
        experimental: true,
    },
    OptionSpec {
        name: "VICTORY_SHADER_OPT",
        default: "255",
        values: &["0", "63", "127", "255"],
        en: "Select an optimization mask. 0 disables all passes, 63 disables WIDE loads, 127 disables GUARD_BR.",
        ru: "Маска оптимизаций. 0 отключает все проходы, 63 отключает WIDE Loads, 127 отключает GUARD_BR.",
        diagnostics: false,
        experimental: false,
    },
    OptionSpec {
        name: "VICTORY_RDNA_FLOAT",
        default: "auto",
        values: &["0", "1", "2", "3", "4", "5", "6", "7"],
        en: "Float mask: 1 min/max, 2 legacy multiply, 4 median-of-three. Overrides the adapter default and can change results.",
        ru: "Маска float: 1 min/max, 2 legacy multiply, 4 медиана трёх. Переопределение выбора GPU может изменить результат.",
        diagnostics: false,
        experimental: true,
    },
    OptionSpec {
        name: "VICTORY_D3D12_WARP",
        default: "0",
        values: &["0", "1"],
        en: "Use software D3D12 for investigation. The game will run much slower.",
        ru: "Включает программный D3D12 для диагностики. Игра будет работать значительно медленнее.",
        diagnostics: true,
        experimental: false,
    },
    OptionSpec {
        name: "VICTORY_D3D12_DEBUG",
        default: "off",
        values: &["1"],
        en: "Enable the Windows D3D12 debug layer. Requires Graphics Tools and adds overhead.",
        ru: "Включает слой отладки D3D12. Требует Graphics Tools и увеличивает нагрузку.",
        diagnostics: true,
        experimental: false,
    },
    OptionSpec {
        name: "VICTORY_D3D12_DRED",
        default: "off",
        values: &["1", "light", "faults"],
        en: "Collect device removal data. Full breadcrumbs and markers affect performance.",
        ru: "Собирает данные при потере устройства. Полные маркеры и трассировка влияют на производительность.",
        diagnostics: true,
        experimental: false,
    },
    OptionSpec {
        name: "VICTORY_D3D12_GBV",
        default: "off",
        values: &["1"],
        en: "Enable GPU validation. Requires the debug layer and is expensive.",
        ru: "Включает GPU validation. Требует слой отладки и существенно замедляет работу.",
        diagnostics: true,
        experimental: false,
    },
    OptionSpec {
        name: "VICTORY_PIPELINE_BOOK",
        default: "off",
        values: &["1"],
        en: "Record encountered pipelines in the cache for the Warm command. Adds I/O.",
        ru: "Записывает встреченные пайплайны в кэш для Warm. Увеличивает нагрузку на диск.",
        diagnostics: false,
        experimental: false,
    },
];

#[derive(Clone, Default)]
pub struct Build {
    pub version: Option<String>,
    pub commit: Option<String>,
    pub diagnostics: Option<bool>,
    pub debug_assertions: Option<bool>,
    pub shaders: bool,
    pub warm: bool,
    pub cache_info: bool,
    pub hash: String,
}

pub fn development_build(path: &Path, build: Option<&Build>) -> bool {
    build
        .and_then(|b| b.debug_assertions)
        .unwrap_or_else(|| storage::runtime_folder(path) == Some("debug"))
}

pub fn build_name(path: &Path, build: Option<&Build>) -> &'static str {
    if development_build(path, build) {
        return "Debug — Development Only";
    }
    let diagnostics = build.and_then(|b| b.diagnostics);
    match (storage::runtime_folder(path), diagnostics) {
        (Some("diag"), Some(true) | None) => "Diag — Optimized / Diagnostics",
        (Some("release"), Some(false) | None) => "Release — Optimized",
        (_, Some(true)) => "Custom — Diagnostics",
        (_, _) => "Custom runtime",
    }
}

pub struct Prepared {
    pub executable: PathBuf,
    stamp: Stamp,
    pub console: Console,
    pub build: Build,
    pub layout: Layout,
    pub config: PathBuf,
    pub overrides: BTreeMap<String, String>,
    title_stamp: Stamp,
    pub title_bytes: u64,
    pub title_hash: Option<String>,
    pub title_build: Option<String>,
    title_args: Vec<String>,
}

#[derive(Clone, PartialEq, Eq)]
struct Stamp(u64, SystemTime);

fn stamp(path: &Path) -> Result<Stamp> {
    let metadata = fs::metadata(path)?;
    ensure!(metadata.is_file(), "not a file: {}", path.display());
    Ok(Stamp(metadata.len(), metadata.modified()?))
}

fn command(executable: &Path) -> Command {
    let mut command = Command::new(executable);
    command
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null());
    for name in std::env::vars_os().map(|(key, _)| key) {
        if inherited_runtime_switch(&name) {
            command.env_remove(name);
        }
    }
    command
}

fn inherited_runtime_switch(name: &std::ffi::OsStr) -> bool {
    let upper = name.to_string_lossy().to_ascii_uppercase();
    upper.starts_with("VICTORY_") || matches!(upper.as_str(), "RUST_LOG" | "RUST_BACKTRACE")
}

fn title_args(title: &Path, console: Console, execute: bool) -> Vec<OsString> {
    let mut args = vec![
        "run".into(),
        title.as_os_str().to_owned(),
        "--console".into(),
        console.arg().into(),
    ];
    if execute {
        args.push("--execute".into());
    }
    args
}

impl Prepared {
    pub fn cwd(&self) -> PathBuf {
        storage::runtime_path(&self.layout.logs)
    }

    fn environment(&self) -> BTreeMap<String, OsString> {
        let mut env = BTreeMap::new();
        for (key, path) in [
            ("VICTORY_CONFIG", &self.config),
            ("VICTORY_GAME_DIR", &self.layout.paths.game_dir),
            ("VICTORY_CACHE_DIR", &self.layout.paths.cache_dir),
            ("VICTORY_DATA_DIR", &self.layout.paths.data_dir),
        ] {
            env.insert(key.into(), storage::runtime_path(path).into_os_string());
        }
        env.insert("VICTORY_D3D12_WARP".into(), "0".into());
        env.extend(
            self.overrides
                .iter()
                .map(|(key, value)| (key.clone(), value.into())),
        );
        if self.overrides.contains_key("VICTORY_CAPTURE_FRAMES") {
            env.insert(
                "VICTORY_CAPTURE".into(),
                self.cwd().join("deviant-frames").into_os_string(),
            );
        }
        env
    }

    fn command(&self) -> Command {
        let mut command = command(&self.executable);
        command.current_dir(self.cwd()).envs(self.environment());
        command
    }

    pub fn modified(&self) -> SystemTime {
        self.stamp.1
    }

    pub fn changed(&self) -> bool {
        stamp(&self.executable).map_or(true, |new| new != self.stamp)
            || stamp(&self.layout.title).map_or(true, |new| new != self.title_stamp)
    }
    pub fn args(&self, job: Job) -> Vec<OsString> {
        match job {
            Job::Launch => {
                let mut args = title_args(
                    &storage::runtime_path(&self.layout.title),
                    self.console,
                    true,
                );
                let title_args = self.title_args.iter().filter(|arg| !arg.trim().is_empty());
                if title_args.clone().next().is_some() {
                    args.push("--".into());
                    args.extend(title_args.map(OsString::from));
                }
                args
            }
            Job::Shaders => vec![
                "shaders".into(),
                storage::runtime_path(&self.layout.paths.game_dir).into_os_string(),
            ],
            Job::Warm => vec!["warm".into(), "--used".into()],
        }
    }

    pub fn env_display(&self) -> String {
        self.environment()
            .into_iter()
            .map(|(k, v)| format!("{k}={}\n", v.to_string_lossy()))
            .collect()
    }

    pub fn powershell(&self) -> String {
        use std::fmt::Write as _;
        let quote =
            |value: &std::ffi::OsStr| format!("'{}'", value.to_string_lossy().replace('\'', "''"));
        let mut text = String::from(
            "& {\n  $p = [System.Diagnostics.ProcessStartInfo]::new()\n  $p.UseShellExecute = $false\n  $p.CreateNoWindow = $true\n",
        );
        let _ = writeln!(
            text,
            "  $p.FileName = {}\n  $p.WorkingDirectory = {}",
            quote(self.executable.as_os_str()),
            quote(self.cwd().as_os_str())
        );
        text.push_str("  foreach ($k in @($p.Environment.Keys)) { if ($k -like 'VICTORY_*' -or $k -in 'RUST_LOG','RUST_BACKTRACE') { [void] $p.Environment.Remove($k) } }\n");
        for (key, value) in self.environment() {
            let _ = writeln!(text, "  $p.Environment['{key}'] = {}", quote(&value));
        }
        for arg in self.args(Job::Launch) {
            let _ = writeln!(text, "  $p.ArgumentList.Add({})", quote(&arg));
        }
        text.push_str(concat!(
            "  if ($p.Environment.ContainsKey('VICTORY_CAPTURE')) { [void] [IO.Directory]::CreateDirectory($p.Environment['VICTORY_CAPTURE']) }\n",
            "  $p.RedirectStandardOutput = $true\n",
            "  $p.RedirectStandardError = $true\n",
            "  $log = [IO.Path]::Combine($p.WorkingDirectory, 'deviant-repro-' + [Guid]::NewGuid().ToString('N'))\n",
            "  $out = [IO.File]::Create($log + '.stdout.log')\n",
            "  $err = [IO.File]::Create($log + '.stderr.log')\n",
            "  try {\n",
            "    $child = [System.Diagnostics.Process]::Start($p)\n",
            "    $read = @($child.StandardOutput.BaseStream.CopyToAsync($out), $child.StandardError.BaseStream.CopyToAsync($err))\n",
            "    $child.WaitForExit()\n",
            "    [Threading.Tasks.Task]::WhenAll([Threading.Tasks.Task[]] $read).GetAwaiter().GetResult()\n",
            "    $child.ExitCode\n",
            "  } finally { $out.Dispose(); $err.Dispose() }\n",
            "}\n"
        ));
        text
    }

    pub fn shader_marker(&self, root: &Path) -> Result<Option<PathBuf>> {
        if !self.build.cache_info {
            return Ok(None);
        }
        let (status, output) =
            capture(self.command(), root, &[std::ffi::OsStr::new("cache-info")])?;
        let key = output
            .lines()
            .find_map(|line| line.strip_prefix("shader_key="))
            .filter(|value| value.len() == 64 && valid_commit(value))
            .filter(|_| status.success())
            .with_context(|| format!("runtime cache inspection failed ({status}): {output}"))?;
        let mut hasher = blake3::Hasher::new();
        for value in [
            self.layout.paths.game_dir.as_os_str().as_encoded_bytes(),
            self.title_hash
                .as_deref()
                .context("missing title identity")?
                .as_bytes(),
        ] {
            hasher.update(value);
            hasher.update(&[0]);
        }
        Ok(Some(self.layout.paths.cache_dir.join("shaders").join(
            format!(".deviant-{}-{key}.toml", hasher.finalize().to_hex()),
        )))
    }

    pub fn check_shader_cache(&self, root: &Path) -> Result<CacheCheck> {
        let Some(marker) = self.shader_marker(root)? else {
            return Ok(CacheCheck::Unavailable);
        };
        if let Some(report) = read_shader_report(&marker) {
            return Ok(CacheCheck::Complete(report));
        }
        let marker_name = marker.file_name().unwrap().to_string_lossy();
        let package = marker_name.rsplit_once('-').unwrap().0;
        let different = std::fs::read_dir(marker.parent().unwrap()).is_ok_and(|entries| {
            entries.flatten().any(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                name.split_at_checked(package.len())
                    .is_some_and(|(prefix, suffix)| {
                        prefix == package
                            && suffix.starts_with('-')
                            && suffix.ends_with(".toml")
                            && name != marker_name
                    })
            })
        });
        Ok(if different {
            CacheCheck::Different
        } else {
            CacheCheck::Missing
        })
    }

    pub fn has_pipeline_history(&self) -> bool {
        let dir = self.layout.paths.cache_dir.join("pipelines");
        [
            "known-shaders.bin",
            "known-pipelines.bin",
            "early-pipelines.txt",
        ]
        .iter()
        .all(|file| {
            dir.join(file)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0)
        })
    }

    pub fn same_revision(&self, launcher_commit: Option<&str>) -> bool {
        launcher_commit.is_some() && self.build.commit.as_deref() == launcher_commit
    }
}

fn capture(
    mut command: Command,
    root: &Path,
    args: &[&std::ffi::OsStr],
) -> Result<(ExitStatus, String)> {
    let mut output = tempfile::tempfile_in(root)?;
    command
        .args(args)
        .stdout(output.try_clone()?)
        .stderr(output.try_clone()?);
    let mut child = command.spawn().context("starting the runtime CLI")?;
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= Duration::from_secs(30) {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("runtime CLI did not respond within 30 seconds");
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    use std::io::{Seek, SeekFrom};
    output.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    output.take(64 * 1024).read_to_end(&mut bytes)?;
    Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
}

fn valid_commit(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn prepare(settings: &Settings, root: &Path, previous: Option<&Prepared>) -> Result<Prepared> {
    let exe = &settings.runtime;
    ensure!(exe.is_absolute(), "select victory.exe");
    let file_stamp = stamp(exe).with_context(|| format!("opening {}", exe.display()))?;
    let executable = exe.canonicalize()?;
    ensure!(
        executable
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
        "select a Windows executable"
    );
    let same_build = previous.filter(|p| p.executable == executable && p.stamp == file_stamp);
    let build = if let Some(old) = same_build {
        old.build.clone()
    } else {
        let cli = |args: &[&str]| {
            let args: Vec<_> = args.iter().map(std::ffi::OsStr::new).collect();
            let mut command = command(&executable);
            command.current_dir(root);
            capture(command, root, &args)
        };
        let (version_status, version) = cli(&["--version"])?;
        ensure!(
            version_status.success(),
            "runtime --version failed ({version_status}): {version}"
        );
        let version = version
            .lines()
            .find_map(|line| line.trim().strip_prefix("victory "))
            .and_then(|v| semver::Version::parse(v).ok())
            .context("selected executable does not identify itself as the victory CLI")?;
        let (help_status, help) = cli(&["run", "--help"])?;
        ensure!(
            help_status.success()
                && ["--console", "series-s", "series-x", "--execute"]
                    .iter()
                    .all(|arg| help.contains(arg)),
            "runtime lacks the required Series S/X execution arguments"
        );
        let (status, top) = cli(&["--help"])?;
        ensure!(status.success(), "runtime help failed ({status})");
        let supports = |arg: &str| {
            top.lines()
                .any(|line| line.trim_start().split_ascii_whitespace().next() == Some(arg))
        };
        let mut build = Build {
            version: Some(version.to_string()),
            shaders: supports("shaders"),
            warm: supports("warm")
                && cli(&["warm", "--help"])
                    .is_ok_and(|(status, help)| status.success() && help.contains("--used")),
            cache_info: supports("cache-info"),
            ..Build::default()
        };
        if supports("build-info") {
            let (status, info) = cli(&["build-info"])?;
            ensure!(status.success(), "runtime build-info failed ({status})");
            for (key, value) in info.lines().filter_map(|line| line.split_once('=')) {
                match key {
                    "commit" if valid_commit(value) => build.commit = Some(value.to_owned()),
                    "diagnostics" => build.diagnostics = value.parse().ok(),
                    "debug_assertions" => build.debug_assertions = value.parse().ok(),
                    _ => {}
                }
            }
        } else if supports("replay") {
            build.diagnostics = Some(true);
        }

        build.hash = blake3::Hasher::new()
            .update_reader(File::open(&executable)?)?
            .finalize()
            .to_hex()
            .to_string();
        build
    };
    let layout = storage::layout(settings, root)?;
    let child_paths = storage::Paths {
        game_dir: storage::runtime_path(&layout.paths.game_dir),
        cache_dir: storage::runtime_path(&layout.paths.cache_dir),
        data_dir: storage::runtime_path(&layout.paths.data_dir),
    };
    let config = storage::write_runtime_config(root, &child_paths)?;
    ensure!(
        settings.title_args.iter().map(String::len).sum::<usize>() <= 8192
            && !settings.title_args.iter().any(|arg| arg.contains('\0')),
        "invalid title arguments"
    );
    let mut overrides = BTreeMap::new();
    for (name, value) in &settings.overrides {
        let spec = OPTIONS
            .iter()
            .find(|spec| spec.name == name)
            .context("unknown runtime override in launcher.toml")?;
        ensure!(
            match name.as_str() {
                "VICTORY_KEYS" => valid_scripted_keys(value),
                "VICTORY_CAPTURE_FRAMES" =>
                    !value.is_empty()
                        && value.len() <= 1024
                        && value
                            .split(',')
                            .all(|frame| frame.trim().parse::<u64>().is_ok()),
                _ => spec.values.contains(&value.as_str()),
            },
            "unsupported value for {name}"
        );
        if !spec.diagnostics || build.diagnostics == Some(true) {
            overrides.insert(name.clone(), value.clone());
        }
    }
    if overrides.contains_key("VICTORY_D3D12_GBV") {
        ensure!(
            overrides.contains_key("VICTORY_D3D12_DEBUG"),
            "GPU validation also requires the D3D12 debug layer"
        );
    }
    let title_stamp = stamp(&layout.title)?;
    let title_bytes = title_stamp.0;
    let mut prepared = Prepared {
        executable,
        stamp: file_stamp,
        build,
        console: settings.console,
        layout,
        config,
        overrides,
        title_args: settings.title_args.clone(),
        title_stamp,
        title_bytes,
        title_hash: None,
        title_build: None,
    };
    let (status, output) = capture(prepared.command(), root, &[std::ffi::OsStr::new("config")])?;
    ensure!(
        status.success()
            && !output.contains("POLICY VIOLATION")
            && !output.contains("(does not exist)"),
        "runtime config rejected ({status}): {output}"
    );
    if let Some(old) = same_build.filter(|p| {
        p.layout.title == prepared.layout.title && p.title_stamp == prepared.title_stamp
    }) {
        prepared.title_hash.clone_from(&old.title_hash);
        prepared.title_build.clone_from(&old.title_build);
    } else {
        let (status, output) = capture(
            prepared.command(),
            root,
            &[
                std::ffi::OsStr::new("inspect"),
                storage::runtime_path(&prepared.layout.title).as_os_str(),
            ],
        )?;
        ensure!(
            status.success()
                && output
                    .lines()
                    .any(|line| line.split_whitespace().eq(["kind", "exe"])),
            "runtime could not inspect the game executable ({status}): {output}"
        );
        prepared.title_hash = output.lines().find_map(|line| {
            let hash = line.strip_prefix("blake3")?.trim();
            (hash.len() == 64 && valid_commit(hash)).then(|| hash.to_owned())
        });
        {
            let argv = title_args(
                &storage::runtime_path(&prepared.layout.title),
                prepared.console,
                false,
            );
            let args: Vec<_> = argv.iter().map(OsString::as_os_str).collect();
            let (status, output) = capture(prepared.command(), root, &args)?;
            ensure!(
                status.success()
                    && output.contains("not executing")
                    && !output.lines().any(|line| line.starts_with("missing dlls")),
                "runtime could not bind the title package ({status}): {output}"
            );
            prepared.title_build = output.lines().find_map(|line| {
                let value = line
                    .strip_prefix("build          ")?
                    .split_once(" (")?
                    .0
                    .trim();
                (!value.is_empty()
                    && value.len() < 80
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b" .-_".contains(&b)))
                .then(|| value.to_owned())
            });
        }
    }
    ensure!(
        stamp(&prepared.executable)? == prepared.stamp,
        "runtime was rebuilt during validation; validate again"
    );
    Ok(prepared)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Launch,
    Shaders,
    Warm,
}

impl Job {
    pub fn name(self) -> &'static str {
        match self {
            Self::Launch => "run",
            Self::Shaders => "shaders",
            Self::Warm => "warm",
        }
    }
}

#[derive(Default)]
pub struct Live {
    pub lines: VecDeque<String>,
    pub revision: u64,
    pub running_pid: Option<u32>,
    pub renderer_ready: bool,
    pub error_lines: u64,
    pub title_exit: Option<i64>,
    pub exception: Option<u32>,
    pub progress: Option<(u64, u64)>,
    pub shader_summary: Option<(u64, Option<u64>)>,
    pub warm_summary: Option<(u64, u64, u64)>,
    pub warm_planned: Option<u64>,
    pub cache_counts: Option<(u64, u64)>,
}

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
pub struct ShaderReport {
    pub cached: u64,
    pub refused: u64,
    pub seconds: f32,
}

#[derive(Clone, Copy)]
pub enum CacheCheck {
    Unavailable,
    Missing,
    Different,
    Complete(ShaderReport),
}

pub fn read_shader_report(marker: &Path) -> Option<ShaderReport> {
    let report: ShaderReport = toml::from_str(&std::fs::read_to_string(marker).ok()?).ok()?;
    // shortcut: the ledger is a completed scan, full integrity requires a fresh runtime scan.
    let has_entries = std::fs::read_dir(marker.parent()?)
        .ok()?
        .flatten()
        .any(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_dir())
                && entry.file_name().to_str().is_some_and(|name| {
                    name.len() == 2 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
                && std::fs::read_dir(entry.path()).is_ok_and(|mut dir| dir.next().is_some())
        });
    (report.cached > 0 && has_entries).then_some(report)
}

pub type Logs = Arc<Mutex<Live>>;

struct DiskLog {
    file: File,
    failed: bool,
}

fn stream(pipe: impl Read, file: &Mutex<DiskLog>, log: &Logs, prefix: &str) {
    let mut pipe = BufReader::new(pipe);
    let mut raw = Vec::with_capacity(1024);
    loop {
        raw.clear();
        // Keep even unterminated or very long output bounded.
        let read = pipe
            .by_ref()
            .take(LINE_BYTES as u64)
            .read_until(b'\n', &mut raw);
        match read {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) => {
                let mut live = log.lock().unwrap();
                push_line(&mut live, format!("log read error ({prefix}): {error}"));
                break;
            }
        }
        let line = String::from_utf8_lossy(&raw);
        let line = line.trim_end_matches(['\r', '\n']);
        let record = format!("[{prefix}] {line}");
        {
            let mut disk = file.lock().unwrap();
            if !disk.failed {
                disk.failed = writeln!(disk.file, "{record}").is_err();
            }
        }
        let clean = strip_ansi(line);
        let mut live = log.lock().unwrap();
        if clean.contains("host D3D12 device ready") {
            live.renderer_ready = true;
        }
        if clean.starts_with("Error:") {
            live.error_lines += 1;
        }
        if let Some(code) = clean
            .strip_prefix("title exited with ")
            .and_then(|code| code.parse().ok())
        {
            live.title_exit = Some(code);
        }
        if let Some(code) = exception_code(&clean) {
            live.exception = Some(code);
        }
        if let Some((hits, misses)) = cache_counts(&clean) {
            live.cache_counts = Some((hits, misses));
        }
        if let Some((count, tail)) = clean.split_once(" shaders in the cache,")
            && let Ok(count) = count.parse()
        {
            let refused = tail
                .trim_start()
                .split_once(" do not translate")
                .and_then(|(count, _)| count.parse().ok());
            live.shader_summary = Some((count, refused));
        }
        if let Some((count, after)) = clean.split_once(" made in ")
            && let (Ok(made), Some((refused, crashed))) = (
                count.parse(),
                after
                    .split_once(" s (")
                    .map(|(_, counts)| counts)
                    .and_then(|counts| counts.split_once(" have no host pipeline, ")),
            )
            && let (Ok(refused), Some(crashed)) = (
                refused.parse(),
                crashed
                    .split_whitespace()
                    .next()
                    .and_then(|value| value.parse().ok()),
            )
        {
            live.warm_summary = Some((made, refused, crashed));
        }
        if clean.contains(" pipelines known, ")
            && let Some((_, plan)) = clean.rsplit_once("; ")
            && let Some((count, _)) = plan.split_once(" to make, ")
        {
            live.warm_planned = count.parse().ok();
        }
        let mut words = clean.split_whitespace();
        if let (Some(n), Some("of"), Some(total)) = (words.next(), words.next(), words.next())
            && let (Ok(n), Ok(total)) =
                (n.parse::<u64>(), total.trim_end_matches(',').parse::<u64>())
            && total > 0
            && n <= total
        {
            live.progress = Some((n, total));
        }
        push_line(&mut live, format!("[{prefix}] {clean}"));
    }
}

pub fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            if !c.is_control() || c == '\t' {
                out.push(c);
            }
            continue;
        }
        match chars.next() {
            Some('[') => {
                let _ = chars.find(|c| ('@'..='~').contains(c));
            }
            Some(']' | 'P' | '^' | '_') => {
                let mut escape = false;
                let _ = chars.find(|&c| {
                    let end = c == '\u{7}' || (escape && c == '\\');
                    escape = c == '\u{1b}';
                    end
                });
            }
            _ => {}
        }
    }
    out
}

fn exception_code(line: &str) -> Option<u32> {
    let code = line
        .strip_prefix("VIctory: unhandled exception 0x")?
        .split_whitespace()
        .next()?;
    u32::from_str_radix(code, 16).ok()
}

fn cache_counts(line: &str) -> Option<(u64, u64)> {
    let (_, counts) = line.split_once("shaders from the cache and translated so far hits=")?;
    let (hits, misses) = counts.split_once(" misses=")?;
    Some((
        hits.parse().ok()?,
        misses.split_whitespace().next()?.parse().ok()?,
    ))
}

fn push_line(log: &mut Live, line: String) {
    if log.lines.len() == LOG_LINES {
        log.lines.pop_front();
    }
    log.lines.push_back(line);
    log.revision += 1;
}

fn valid_scripted_keys(text: &str) -> bool {
    let seconds = |value: &str| {
        value
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n >= 0.0 && *n <= 86_400.0)
    };
    !text.is_empty()
        && text.len() <= 512
        && text.split(',').all(|entry| {
            let Some((at, key)) = entry.split_once(':') else {
                return false;
            };
            let time_ok = if let Some((a, b)) = at.split_once('-') {
                seconds(a).zip(seconds(b)).is_some_and(|(a, b)| a < b)
            } else {
                seconds(at).is_some()
            };
            let key = key.trim();
            time_ok
                && (matches!(
                    key,
                    "Enter" | "Esc" | "Tab" | "Back" | "Up" | "Down" | "Left" | "Right"
                ) || (key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric()))
        })
}

pub struct Execution {
    pub status: ExitStatus,
    pub elapsed: Duration,
    pub cancelled: bool,
    pub log_failed: bool,
}

pub fn execute(
    prepared: &Prepared,
    job: Job,
    logs: &Logs,
    cancel: &AtomicBool,
    spawned: impl FnOnce(),
) -> Result<Execution> {
    ensure!(
        stamp(&prepared.executable)? == prepared.stamp,
        "victory.exe changed; validate the rebuilt runtime"
    );
    ensure!(
        !cancel.load(Ordering::Relaxed),
        "operation cancelled before it started"
    );
    if job == Job::Launch && prepared.overrides.contains_key("VICTORY_CAPTURE_FRAMES") {
        let dir = prepared.layout.logs.join("deviant-frames");
        victory_core::ensure_outside_repo(&dir)?;
        std::fs::create_dir_all(&dir)?;
        ensure!(
            dir.canonicalize()?.starts_with(&prepared.layout.logs),
            "frame output must stay under the log directory"
        );
    }
    let (log_file, _) = tempfile::Builder::new()
        .prefix(&format!("deviant-{}-", job.name()))
        .suffix(".log")
        .tempfile_in(&prepared.layout.logs)
        .context("opening the local log")?
        .keep()
        .context("preserving the local log")?;
    let file = Mutex::new(DiskLog {
        file: log_file,
        failed: false,
    });
    let started = Instant::now();
    let mut child = prepared
        .command()
        .args(prepared.args(job))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting victory.exe")?;
    let background = if job == Job::Launch {
        None
    } else {
        match crate::platform::ChildGroup::attach(&child) {
            Ok(group) => Some(group),
            Err(_) if child.try_wait()?.is_some() => None,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        }
    };
    logs.lock().unwrap().running_pid = Some(child.id());
    spawned();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let mut cancelled = false;
    let status = std::thread::scope(|scope| -> Result<_> {
        scope.spawn(|| stream(stdout, &file, logs, "stdout"));
        scope.spawn(|| stream(stderr, &file, logs, "stderr"));
        if let Some(group) = &background {
            while child.try_wait()?.is_none() {
                if cancel.load(Ordering::Relaxed) {
                    group.cancel()?;
                    cancelled = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        Ok(child.wait()?)
    })?;
    let disk = file.into_inner().unwrap();
    logs.lock().unwrap().running_pid = None;
    Ok(Execution {
        status,
        elapsed: started.elapsed(),
        cancelled,
        log_failed: disk.failed,
    })
}

pub fn hardware_summary(hw: &Hardware) -> String {
    let model = hw
        .shader_model
        .map_or("?".into(), |(major, minor)| format!("{major}.{minor}"));
    let wave = hw
        .waves
        .map_or("?".into(), |(min, max)| format!("{min}–{max}"));
    let flag = |value: Option<bool>| value.map_or("unknown".to_owned(), |v| v.to_string());
    format!(
        "{} · {:04X}:{:04X} · {} dedicated · driver {} · SM {model} · waves {wave} · mesh {} · barycentrics {}",
        hw.name,
        hw.vendor_id,
        hw.device_id,
        storage::size(hw.dedicated_bytes as u64),
        hw.driver.as_deref().unwrap_or("unknown"),
        flag(hw.mesh),
        flag(hw.barycentrics)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_ansi_text_and_strips_control_sequences() {
        assert_eq!(
            strip_ansi("\x1b[32m INFO\x1b[0m \x1b]8;;url\x07тест\x1b]8;;\x1b\\"),
            " INFO тест"
        );
    }

    #[test]
    fn scripted_input_requires_valid_time_and_title_key() {
        assert!(valid_scripted_keys("2:Enter,4-4.1:W"));
        assert!(!valid_scripted_keys("4-2:Enter"));
        assert!(!valid_scripted_keys("2:Escape"));
    }

    #[test]
    fn public_commit_format_accepts_only_hex() {
        assert!(valid_commit(&"a".repeat(40)));
        assert!(!valid_commit(&"z".repeat(40)));
        assert!(!valid_commit("C:\\Users\\private"));
    }

    #[test]
    fn run_spec_keeps_unicode_path_and_explicit_console() {
        let path = Path::new(r"E:\Тестовые файлы\title.exe");
        let args = title_args(path, Console::SeriesS, true);
        assert_eq!(args[1], path);
        assert_eq!(&args[2..], ["--console", "series-s", "--execute"]);
        let args = title_args(path, Console::SeriesX, false);
        assert_eq!(&args[2..], ["--console", "series-x"]);
    }

    #[test]
    fn filters_inherited_runtime_switches_case_insensitively() {
        let os = std::ffi::OsStr::new;
        assert!(inherited_runtime_switch(os("victory_rdna_float")));
        assert!(inherited_runtime_switch(os("rUSt_LoG")));
        assert!(!inherited_runtime_switch(os("PATH")));
    }

    #[test]
    fn report_extracts_only_the_exception_code() {
        assert_eq!(
            exception_code("VIctory: unhandled exception 0x80000003 at private"),
            Some(0x80000003)
        );
        assert_eq!(
            exception_code("VIctory: first-chance exception 0x80000003 at private"),
            None
        );
    }

    #[test]
    fn parses_runtime_cache_statistics_with_optional_log_context() {
        assert_eq!(
            cache_counts("INFO: shaders from the cache and translated so far hits=1935 misses=0"),
            Some((1935, 0))
        );
        assert_eq!(cache_counts("hits=1935 misses=0"), None);
    }

    #[test]
    fn debug_build_metadata_takes_precedence_over_the_directory() {
        let build = Build {
            debug_assertions: Some(true),
            ..Build::default()
        };
        assert!(development_build(
            Path::new("target/release/victory.exe"),
            Some(&build)
        ));
        assert!(development_build(
            Path::new("target/debug/victory.exe"),
            None
        ));
        assert_eq!(
            build_name(Path::new("target/diag/victory.exe"), None),
            "Diag — Optimized / Diagnostics"
        );
    }

    #[test]
    fn live_log_has_a_fixed_line_limit() {
        let mut live = Live::default();
        for n in 0..=LOG_LINES {
            push_line(&mut live, n.to_string());
        }
        assert_eq!(live.lines.len(), LOG_LINES);
        assert_eq!(live.lines.front().unwrap(), "1");
    }
}
