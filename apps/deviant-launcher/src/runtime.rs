use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, ensure};
use victory_gpu::capabilities::Hardware;

use crate::storage::{self, Console, Layout, Settings};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const LOG_LINES: usize = 240;
pub const WINDOW_LIMIT: &str = "VICTORY_WINDOW_MAX";
pub const WINDOW_LIMITS: &[&str] = &["1280x720", "1920x1080", "2560x1440"];
const LOG_BYTES: usize = 16 * 1024 * 1024;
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
        default: "127",
        values: &["0", "63", "127"],
        en: "Select an optimization mask. 0 disables all passes, 63 disables WIDE loads.",
        ru: "Маска оптимизаций. 0 отключает все проходы, 63 отключает WIDE Loads.",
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

#[derive(Default)]
pub struct Build {
    pub version: Option<String>,
    pub commit: Option<String>,
    pub diagnostics: Option<bool>,
    pub shaders: bool,
    pub warm: bool,
}

pub struct Prepared {
    pub executable: PathBuf,
    stamp: Stamp,
    pub console: Console,
    pub build: Build,
    pub layout: Layout,
    pub config: PathBuf,
    pub overrides: BTreeMap<String, String>,
    pub title_bytes: u64,
    pub title_hash: Option<String>,
    pub title_build: Option<String>,
    pub newer: Option<PathBuf>,
}

#[derive(PartialEq, Eq)]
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
    fn command(&self) -> Command {
        let mut command = command(&self.executable);
        command
            .current_dir(&self.layout.logs)
            .env("VICTORY_CONFIG", &self.config)
            .env("VICTORY_GAME_DIR", &self.layout.paths.game_dir)
            .env("VICTORY_CACHE_DIR", &self.layout.paths.cache_dir)
            .env("VICTORY_DATA_DIR", &self.layout.paths.data_dir)
            .env("VICTORY_D3D12_WARP", "0")
            .envs(&self.overrides);
        command
    }

    pub fn args(&self, job: Job) -> Vec<OsString> {
        match job {
            Job::Launch => title_args(&self.layout.title, self.console, true),
            Job::Shaders => vec![
                "shaders".into(),
                self.layout.paths.game_dir.as_os_str().to_owned(),
            ],
            Job::Warm => vec!["warm".into()],
        }
    }

    pub fn env_display(&self) -> String {
        let mut lines = format!(
            "VICTORY_CONFIG={}\nVICTORY_GAME_DIR={}\nVICTORY_CACHE_DIR={}\nVICTORY_DATA_DIR={}\nVICTORY_D3D12_WARP={}\n",
            self.config.display(),
            self.layout.paths.game_dir.display(),
            self.layout.paths.cache_dir.display(),
            self.layout.paths.data_dir.display(),
            self.overrides
                .get("VICTORY_D3D12_WARP")
                .map_or("0", String::as_str)
        );
        for (key, value) in self
            .overrides
            .iter()
            .filter(|(k, _)| *k != "VICTORY_D3D12_WARP")
        {
            lines.push_str(&format!("{key}={value}\n"));
        }
        lines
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

pub fn prepare(settings: &Settings, root: &Path, bind: bool) -> Result<Prepared> {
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
        warm: supports("warm"),
        ..Build::default()
    };
    if supports("build-info") {
        let (status, info) = cli(&["build-info"])?;
        ensure!(status.success(), "runtime build-info failed ({status})");
        for (key, value) in info.lines().filter_map(|line| line.split_once('=')) {
            match key {
                "commit" if valid_commit(value) => build.commit = Some(value.to_owned()),
                "diagnostics" => build.diagnostics = value.parse().ok(),
                _ => {}
            }
        }
    } else if supports("replay") {
        build.diagnostics = Some(true);
    }

    let layout = storage::layout(settings, root)?;
    let config = storage::write_runtime_config(root, &layout.paths)?;
    let newer = storage::find_runtimes().into_iter().find(|other| {
        other
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t > file_stamp.1)
    });
    let mut overrides = BTreeMap::new();
    for (name, value) in &settings.overrides {
        let spec = OPTIONS
            .iter()
            .find(|spec| spec.name == name)
            .context("unknown runtime override in launcher.toml")?;
        ensure!(
            spec.values.contains(&value.as_str()),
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
    let title_bytes = layout.title.metadata()?.len();
    let mut prepared = Prepared {
        executable,
        stamp: file_stamp,
        build,
        console: settings.console,
        layout,
        config,
        overrides,
        newer,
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
    let (status, output) = capture(
        prepared.command(),
        root,
        &[
            std::ffi::OsStr::new("inspect"),
            prepared.layout.title.as_os_str(),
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
    if bind {
        let argv = title_args(&prepared.layout.title, prepared.console, false);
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
}

pub type Logs = Arc<Mutex<Live>>;

struct DiskLog {
    file: File,
    bytes: usize,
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
            if !disk.failed && disk.bytes + record.len() < LOG_BYTES {
                disk.failed = writeln!(disk.file, "{record}").is_err();
                disk.bytes += record.len() + 1;
            }
        }
        let clean: String = line
            .chars()
            .filter(|&c| !c.is_control() || c == '\t')
            .collect();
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

fn exception_code(line: &str) -> Option<u32> {
    let code = line
        .strip_prefix("VIctory: unhandled exception 0x")?
        .split_whitespace()
        .next()?;
    u32::from_str_radix(code, 16).ok()
}

fn push_line(log: &mut Live, line: String) {
    if log.lines.len() == LOG_LINES {
        log.lines.pop_front();
    }
    log.lines.push_back(line);
    log.revision += 1;
}

pub struct Execution {
    pub status: ExitStatus,
    pub elapsed: Duration,
    pub log_capped: bool,
    pub log_failed: bool,
}

pub fn execute(
    prepared: &Prepared,
    job: Job,
    logs: &Logs,
    spawned: impl FnOnce(),
) -> Result<Execution> {
    ensure!(
        stamp(&prepared.executable)? == prepared.stamp,
        "victory.exe changed; validate the rebuilt runtime"
    );
    let (log_file, _) = tempfile::Builder::new()
        .prefix(&format!("deviant-{}-", job.name()))
        .suffix(".log")
        .tempfile_in(&prepared.layout.logs)
        .context("opening the local log")?
        .keep()
        .context("preserving the local log")?;
    let file = Mutex::new(DiskLog {
        file: log_file,
        bytes: 0,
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
    logs.lock().unwrap().running_pid = Some(child.id());
    spawned();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let status = std::thread::scope(|scope| {
        scope.spawn(|| stream(stdout, &file, logs, "stdout"));
        scope.spawn(|| stream(stderr, &file, logs, "stderr"));
        child.wait()
    })?;
    let disk = file.into_inner().unwrap();
    Ok(Execution {
        status,
        elapsed: started.elapsed(),
        log_capped: disk.bytes >= LOG_BYTES - LINE_BYTES - 32,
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
    fn live_log_has_a_fixed_line_limit() {
        let mut live = Live::default();
        for n in 0..=LOG_LINES {
            push_line(&mut live, n.to_string());
        }
        assert_eq!(live.lines.len(), LOG_LINES);
        assert_eq!(live.lines.front().unwrap(), "1");
    }
}
