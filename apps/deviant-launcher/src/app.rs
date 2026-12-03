use std::collections::VecDeque;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use anyhow::Result;
use eframe::egui::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use victory_gpu::capabilities::Hardware;

use crate::{
    platform::{self, Dialog},
    runtime::{self, Execution, Job, Logs, Prepared},
    storage::{self, Behavior, CacheStats, Console, Settings, Store},
    style::*,
};

#[path = "settings.rs"]
mod settings_view;
#[path = "views.rs"]
mod views;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Overview,
    Graphics,
    Compatibility,
    Cache,
    Diagnostics,
    Advanced,
    Settings,
    About,
}

impl Page {
    const ALL: [Self; 8] = [
        Self::Overview,
        Self::Graphics,
        Self::Compatibility,
        Self::Cache,
        Self::Diagnostics,
        Self::Advanced,
        Self::Settings,
        Self::About,
    ];

    fn description(self) -> (&'static str, &'static str, Icon) {
        match self {
            Self::Overview => ("Overview", "Обзор", Icon::Home),
            Self::Graphics => ("Graphics", "Графика", Icon::Graphics),
            Self::Compatibility => ("Compatibility", "Совместимость", Icon::Chip),
            Self::Cache => ("Shader Cache", "Кэш шейдеров", Icon::Cache),
            Self::Diagnostics => ("Diagnostics", "Диагностика", Icon::Log),
            Self::Advanced => ("Advanced", "Расширенные", Icon::Advanced),
            Self::Settings => ("Settings", "Настройки", Icon::Settings),
            Self::About => ("About", "О программе", Icon::About),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Runtime,
    Game,
    Cache,
    Data,
    Logs,
}

impl Field {
    fn value(self, settings: &Settings) -> &Path {
        match self {
            Self::Runtime => &settings.runtime,
            Self::Game => &settings.paths.game_dir,
            Self::Cache => &settings.paths.cache_dir,
            Self::Data => &settings.paths.data_dir,
            Self::Logs => &settings.logs,
        }
    }
    fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Runtime => ("Runtime executable", "Исполняемый файл runtime"),
            Self::Game => ("Game package", "Папка игры"),
            Self::Cache => ("Cache directory", "Каталог кэша"),
            Self::Data => (
                "Persistent data and saves",
                "Постоянные данные и сохранения",
            ),
            Self::Logs => ("Log directory (optional)", "Каталог логов (необязательно)"),
        }
    }
    fn set(self, settings: &mut Settings, path: PathBuf) {
        *match self {
            Self::Runtime => &mut settings.runtime,
            Self::Game => &mut settings.paths.game_dir,
            Self::Cache => &mut settings.paths.cache_dir,
            Self::Data => &mut settings.paths.data_dir,
            Self::Logs => &mut settings.logs,
        } = path;
    }
}

enum Event {
    Hardware(Result<Hardware>, Option<String>),
    Auto(Vec<PathBuf>, Result<Settings>),
    Pick(Field, Result<Option<PathBuf>>),
    Ready(Result<Box<Prepared>>),
    Started(Job, Arc<Prepared>),
    Finished(Job, Result<Execution>),
    Cache(Result<CacheStats>),
    Clear(Result<()>),
    Releases(Result<Option<platform::Release>>),
    Export(Result<bool>),
}

#[derive(Clone, Copy)]
enum Work {
    Detect,
    Dialog,
    Validate,
    Run(Job),
    Clear,
}

impl Work {
    fn name(self, ru: bool) -> &'static str {
        match self {
            Self::Detect => tr(ru, "Finding local builds…", "Поиск локальных сборок…"),
            Self::Dialog => tr(ru, "Waiting for a file dialog…", "Ожидание выбора файла…"),
            Self::Validate => tr(ru, "Validating configuration…", "Проверка конфигурации…"),
            Self::Run(Job::Launch) => tr(ru, "Game process active", "Процесс игры запущен"),
            Self::Run(Job::Shaders) => tr(ru, "Precompiling shaders…", "Компиляция шейдеров…"),
            Self::Run(Job::Warm) => tr(ru, "Warming pipelines…", "Подготовка пайплайнов…"),
            Self::Clear => tr(ru, "Clearing shader cache…", "Очистка кэша шейдеров…"),
        }
    }
}

pub fn run() -> Result<()> {
    let store = Store::open()?;
    let mark = wordmark()?;
    let icon = window_icon(&mark);
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: ViewportBuilder::default()
            .with_icon(icon)
            .with_inner_size([1010.0, 710.0])
            .with_min_inner_size([590.0, 400.0]),
        ..Default::default()
    };
    eframe::run_native(
        "deVIant Launcher",
        options,
        Box::new(move |cc| {
            let owner = cc
                .window_handle()
                .ok()
                .and_then(|handle| match handle.as_raw() {
                    RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
                    _ => None,
                })
                .unwrap_or(0);
            install(&cc.egui_ctx);
            let logo = cc
                .egui_ctx
                .load_texture("deVIant wordmark", mark, TextureOptions::LINEAR);
            Ok(Box::new(Launcher::new(store, logo, owner, &cc.egui_ctx)))
        }),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))
}

struct Launcher {
    store: Store,
    settings: Settings,
    owner: isize,
    logo: TextureHandle,
    page: Page,
    first_run: bool,
    initial_error: Option<String>,
    error: Option<String>,
    stage: &'static str,
    activity: VecDeque<(String, bool)>,
    tx: mpsc::Sender<Event>,
    rx: mpsc::Receiver<Event>,
    work: Option<Work>,
    work_since: Instant,
    gpu: Option<Result<Hardware>>,
    cpu: Option<String>,
    candidates: Vec<PathBuf>,
    prepared: Option<Arc<Prepared>>,
    known_diagnostics: Option<(PathBuf, bool)>,
    used: Option<(Job, Arc<Prepared>)>,
    last_exit: Option<Execution>,
    live: Logs,
    log_revision: u64,
    log_view: String,
    cache: Option<Result<CacheStats>>,
    scanning: bool,
    checking_updates: bool,
    update_result: Option<Result<Option<platform::Release>>>,
    confirm_clear: bool,
    restored_on_exit: bool,
}

impl Launcher {
    fn new(store: Store, logo: TextureHandle, owner: isize, ctx: &Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let (settings, first_run, initial_error) = match store.load() {
            Ok(Some(settings)) => (settings, false, None),
            Ok(None) => (Settings::default(), true, None),
            Err(error) => (Settings::default(), true, Some(format!("{error:#}"))),
        };
        let mut this = Self {
            store,
            settings,
            owner,
            logo,
            page: Page::Overview,
            first_run,
            initial_error,
            error: None,
            stage: "none",
            activity: VecDeque::new(),
            tx,
            rx,
            work: None,
            work_since: Instant::now(),
            gpu: None,
            cpu: None,
            candidates: Vec::new(),
            prepared: None,
            known_diagnostics: None,
            used: None,
            last_exit: None,
            live: Logs::default(),
            log_revision: 0,
            log_view: String::new(),
            cache: None,
            scanning: false,
            checking_updates: false,
            update_result: None,
            confirm_clear: false,
            restored_on_exit: false,
        };
        this.probe(ctx);
        if this.first_run {
            this.detect(ctx);
        } else {
            this.validate(ctx);
        }
        this
    }

    fn task(&self, ctx: &Context, operation: impl FnOnce() -> Event + Send + 'static) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(operation());
            ctx.request_repaint();
        });
    }

    fn work(&mut self, work: Work) {
        self.work = Some(work);
        self.work_since = Instant::now();
        self.error = None;
    }

    fn record(&mut self, message: impl Into<String>, failed: bool) {
        if self.activity.len() == 5 {
            self.activity.pop_front();
        }
        self.activity.push_back((message.into(), failed));
    }

    fn fail(&mut self, phase: &'static str, error: anyhow::Error) {
        self.stage = phase;
        self.error = Some(format!("{error:#}"));
        self.record(
            tr(
                self.settings.russian,
                "Operation failed. See Diagnostics.",
                "Операция завершилась ошибкой. См. диагностику.",
            ),
            true,
        );
    }

    fn invalidate(&mut self) {
        self.prepared = None;
        self.cache = None;
    }

    fn persist_preferences(&mut self) {
        if self.initial_error.is_none()
            && let Err(error) = self.store.save(&self.settings)
        {
            self.fail("settings", error);
        }
    }

    fn detect(&mut self, ctx: &Context) {
        self.work(Work::Detect);
        self.task(ctx, || {
            Event::Auto(storage::find_runtimes(), storage::import_runtime_settings())
        });
    }

    fn probe(&mut self, ctx: &Context) {
        self.gpu = None;
        self.task(ctx, || {
            Event::Hardware(Hardware::probe().map_err(Into::into), platform::cpu())
        });
    }

    fn pick(&mut self, ctx: &Context, field: Field) {
        self.work(Work::Dialog);
        let owner = self.owner;
        self.task(ctx, move || {
            Event::Pick(
                field,
                platform::pick(
                    if field == Field::Runtime {
                        Dialog::Executable
                    } else {
                        Dialog::Directory
                    },
                    owner,
                ),
            )
        });
    }

    fn validate(&mut self, ctx: &Context) {
        self.prepared = None;
        self.work(Work::Validate);
        let settings = self.settings.clone();
        let root = self.store.root.clone();
        self.task(ctx, move || {
            Event::Ready(runtime::prepare(&settings, &root, true).map(Box::new))
        });
    }

    fn refresh_cache(&mut self, ctx: &Context) {
        if self.scanning || self.settings.paths.cache_dir.as_os_str().is_empty() {
            return;
        }
        self.scanning = true;
        let path = self.settings.paths.cache_dir.clone();
        self.task(ctx, move || Event::Cache(storage::cache_stats(&path)));
    }

    fn execute(&mut self, ctx: &Context, job: Job) {
        if self.prepared.is_none() {
            return;
        }
        self.work(Work::Run(job));
        self.last_exit = None;
        self.live = Logs::default();
        self.log_view.clear();
        self.log_revision = 0;
        let logs = self.live.clone();
        let settings = self.settings.clone();
        let root = self.store.root.clone();
        let notify = self.tx.clone();
        let checked = self.prepared.clone();
        let context = ctx.clone();
        self.task(ctx, move || {
            let result = runtime::prepare(&settings, &root, false).and_then(|mut prepared| {
                if let Some(newer) = &prepared.newer
                    && checked.as_ref().and_then(|current| current.newer.as_ref()) != Some(newer)
                {
                    anyhow::bail!("A newer runtime appeared at {}. Validate again to use the current selection, or choose the newer build.", newer.display());
                }
                prepared.title_build = checked
                    .filter(|p| p.title_hash == prepared.title_hash)
                    .and_then(|p| p.title_build.clone());
                let prepared = Arc::new(prepared);
                runtime::execute(&prepared, job, &logs, || {
                    let _ = notify.send(Event::Started(job, prepared.clone()));
                    context.request_repaint();
                })
            });
            Event::Finished(job, result)
        });
    }

    fn receive(&mut self, ctx: &Context) {
        let ru = self.settings.russian;
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Hardware(result, cpu) => {
                    self.gpu = Some(result);
                    self.cpu = cpu;
                }
                Event::Auto(candidates, imported) => {
                    self.work = None;
                    if let Some(newest) = candidates.first() {
                        self.settings.runtime.clone_from(newest);
                        self.record(
                            tr(
                                ru,
                                "Selected the newest detected runtime.",
                                "Выбрана самая свежая найденная сборка.",
                            ),
                            false,
                        );
                    }
                    self.candidates = candidates;
                    match imported {
                        Ok(imported) => {
                            let fields = [Field::Game, Field::Cache, Field::Data];
                            for field in fields {
                                if field.value(&self.settings).as_os_str().is_empty() {
                                    field
                                        .set(&mut self.settings, field.value(&imported).to_owned());
                                }
                            }
                        }
                        Err(error) => self.fail("import", error),
                    }
                    self.invalidate();
                    if !self.first_run {
                        self.persist_preferences();
                    }
                }
                Event::Pick(field, result) => {
                    self.work = None;
                    match result {
                        Ok(Some(path)) => {
                            field.set(&mut self.settings, path);
                            self.invalidate();
                            if !self.first_run {
                                self.persist_preferences();
                            }
                            if field == Field::Cache {
                                self.refresh_cache(ctx);
                            }
                        }
                        Ok(None) => {}
                        Err(error) => self.fail("dialog", error),
                    }
                }
                Event::Ready(result) => {
                    self.work = None;
                    match result {
                        Ok(prepared) => {
                            if let Err(error) = self.store.save(&self.settings) {
                                self.fail("settings", error);
                                continue;
                            }
                            self.initial_error = None;
                            self.first_run = false;
                            self.stage = "validated";
                            self.known_diagnostics = prepared
                                .build
                                .diagnostics
                                .map(|diag| (self.settings.runtime.clone(), diag));
                            self.prepared = Some(Arc::from(prepared));
                            self.record(
                                tr(
                                    ru,
                                    "Runtime and configuration validated.",
                                    "Сборка и конфигурация проверены.",
                                ),
                                false,
                            );
                            self.refresh_cache(ctx);
                        }
                        Err(error) => self.fail("validation", error),
                    }
                }
                Event::Started(job, prepared) => {
                    self.prepared = Some(prepared.clone());
                    self.used = Some((job, prepared));
                    self.stage = "running";
                    self.record(
                        tr(ru, "Runtime process started.", "Процесс runtime запущен."),
                        false,
                    );
                    if job == Job::Launch && self.settings.behavior == Behavior::Minimize {
                        self.restored_on_exit = true;
                        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                    }
                }
                Event::Finished(job, result) => {
                    self.work = None;
                    if self.restored_on_exit {
                        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                        self.restored_on_exit = false;
                    }
                    match result {
                        Ok(exit) => {
                            self.stage = if exit.status.success() {
                                "exited"
                            } else {
                                "runtime-exit"
                            };
                            if !exit.status.success() {
                                self.error = Some(format!(
                                    "{} {}",
                                    tr(ru, "Runtime exited with", "Код завершения runtime"),
                                    exit.status
                                ));
                                self.page = Page::Diagnostics;
                            }
                            self.record(
                                format!("{}: {}", job.name(), exit.status),
                                !exit.status.success(),
                            );
                            self.last_exit = Some(exit);
                        }
                        Err(error) => {
                            self.prepared = None;
                            self.fail("launch", error);
                            self.page = Page::Diagnostics;
                        }
                    }
                    self.refresh_cache(ctx);
                }
                Event::Cache(result) => {
                    self.scanning = false;
                    self.cache = Some(result);
                }
                Event::Clear(result) => {
                    self.work = None;
                    self.cache = None;
                    match result {
                        Ok(()) => self.record(
                            tr(
                                ru,
                                "Shader and pipeline caches cleared.",
                                "Кэши шейдеров и пайплайнов очищены.",
                            ),
                            false,
                        ),
                        Err(error) => self.fail("cache-clear", error),
                    }
                    self.refresh_cache(ctx);
                }
                Event::Releases(result) => {
                    self.checking_updates = false;
                    self.update_result = Some(result);
                }
                Event::Export(result) => {
                    self.work = None;
                    match result {
                        Ok(true) => self.record(
                            tr(
                                ru,
                                "Public report exported.",
                                "Публичный отчёт экспортирован.",
                            ),
                            false,
                        ),
                        Ok(false) => {}
                        Err(error) => self.fail("report", error),
                    }
                }
            }
        }
    }

    fn ready(&self) -> bool {
        self.prepared.is_some()
            && self.work.is_none()
            && (self.gpu.as_ref().is_some_and(Result::is_ok) || self.warp())
            && std::arch::is_x86_feature_detected!("avx2")
    }

    fn warp(&self) -> bool {
        self.prepared.as_ref().is_some_and(|p| {
            p.overrides
                .get("VICTORY_D3D12_WARP")
                .is_some_and(|v| v == "1")
        })
    }

    fn status(&self) -> (&'static str, Color32) {
        let ru = self.settings.russian;
        if let Some(work) = self.work {
            if matches!(work, Work::Run(Job::Launch))
                && self.live.lock().unwrap().running_pid.is_none()
            {
                return (tr(ru, "Starting game…", "Запуск игры…"), AMBER);
            }
            return (work.name(ru), AMBER);
        }
        if self.error.is_some() {
            return (tr(ru, "Check Diagnostics", "См. диагностику"), ERROR);
        }
        if self.ready() {
            (tr(ru, "Ready to launch", "Готово к запуску"), GREEN)
        } else {
            (tr(ru, "Setup required", "Требуется настройка"), MUTED)
        }
    }
}

fn tr(ru: bool, english: &'static str, russian: &'static str) -> &'static str {
    if ru { russian } else { english }
}

fn path_text(path: &Path) -> String {
    path.display().to_string()
}

fn primary(text: &str) -> Button<'_> {
    Button::new(RichText::new(text).strong().color(Color32::WHITE))
        .fill(Color32::from_rgb(181, 0, 76))
        .stroke(Stroke::new(1.0_f32, PINK))
        .min_size(vec2(132.0, 37.0))
}

fn status_line(ui: &mut Ui, status: &str, color: Color32) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(8.0, 12.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 3.2, color);
        ui.label(RichText::new(status).color(color).size(12.0));
    });
}
