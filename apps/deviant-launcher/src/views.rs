use super::*;

impl eframe::App for Launcher {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.receive(ctx);
        self.tick(ctx);
        let ru = self.settings.russian;
        let busy = self.work.is_some();
        let working = matches!(self.work, Some(Work::Run(_) | Work::Clear));
        if ctx.input(|i| i.viewport().close_requested()) && working {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.restored_on_exit = true;
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }

        TopBottomPanel::top("navigation")
            .frame(Frame::new().fill(BG).stroke(Stroke::new(1.0_f32, BORDER)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let widths = Page::ALL
                        .iter()
                        .map(|page| {
                            ui.painter()
                                .layout_no_wrap(
                                    page.label(ru).into(),
                                    FontId::proportional(14.0),
                                    TEXT,
                                )
                                .size()
                                .x
                                + 25.0
                        })
                        .sum::<f32>()
                        + 3.0 * ui.spacing().item_spacing.x;
                    ui.add_space(
                        ((ui.available_width() - widths) / 2.0 - ui.spacing().item_spacing.x)
                            .max(0.0),
                    );
                    for page in Page::ALL {
                        if nav(ui, page.label(ru), self.page == page).clicked() {
                            self.page = page;
                        }
                    }
                });
            });

        TopBottomPanel::bottom("status")
            .frame(
                Frame::new()
                    .fill(SIDEBAR)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(Margin::symmetric(14, 4)),
            )
            .show(ctx, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for page in [Page::Diagnostics, Page::Developer] {
                        if ui
                            .selectable_label(self.page == page, page.label(ru))
                            .clicked()
                        {
                            self.page = page;
                        }
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let gpu = self
                            .gpu
                            .as_ref()
                            .and_then(|gpu| gpu.as_ref().ok())
                            .map(|hw| hw.name.trim_start_matches("NVIDIA GeForce "));
                        let ram =
                            self.system
                                .as_ref()
                                .and_then(|sys| sys.memory)
                                .map(|(total, _)| {
                                    format!("{:.0} GB RAM", total as f64 / storage::GIB as f64)
                                });
                        let hardware = match (gpu, ram) {
                            (Some(gpu), Some(ram)) => format!("{gpu} · {ram}"),
                            (Some(gpu), None) => gpu.into(),
                            _ => "Direct3D 12".into(),
                        };
                        ui.add(Label::new(RichText::new(hardware).small().color(MUTED)).truncate());
                    });
                });
            });

        CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(14, 14)),
            )
            .show(ctx, |ui| {
                ScrollArea::vertical()
                    .id_salt((self.page as u8, self.settings_page as u8))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let width = ui.available_width().min(920.0);
                        ui.horizontal_top(|ui| {
                            let pad = (ui.available_width() - width) / 2.0;
                            if pad > ui.spacing().item_spacing.x {
                                ui.add_space(pad - ui.spacing().item_spacing.x);
                            }
                            ui.allocate_ui_with_layout(
                                vec2(width, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_width(width);
                                    match self.page {
                                        Page::Play => self.overview(ui, ctx),
                                        Page::Setup => self.game_setup(ui, ctx, busy),
                                        Page::Shaders => self.shaders(ui, ctx),
                                        Page::Diagnostics => self.diagnostics(ui, ctx),
                                        Page::Developer => self.developer(ui, busy),
                                        Page::Settings => self.settings(ui, ctx, busy),
                                    }
                                },
                            );
                        });
                    });
            });

        if self.about_open {
            let mut open = true;
            Window::new(tr(ru, "About deVIant", "О deVIant"))
                .open(&mut open)
                .default_width(420.0)
                .collapsible(false)
                .show(ctx, |ui| self.about(ui));
            self.about_open = open;
        }
        if self.confirm_restore {
            self.restore_dialog(ctx, busy);
        }
        if self.confirm_clear {
            let mut open = true;
            Window::new(tr(ru, "Clear shader cache?", "Очистить кэш шейдеров?")).collapsible(false).resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO).default_width(385.0).open(&mut open).show(ctx, |ui| {
                    ui.label(tr(ru, "This deletes translated shaders and cached pipelines. Future runs may compile them again.",
                        "Будут удалены переведённые шейдеры и кэш пайплайнов. При следующем запуске они могут компилироваться заново."));
                    ui.horizontal_wrapped(|ui| {
                        for (kind, label) in [
                            (storage::CacheKind::Both, tr(ru,"Both","Оба")),
                            (storage::CacheKind::Shaders, tr(ru,"Shaders","Шейдеры")),
                            (storage::CacheKind::Pipelines, tr(ru,"Pipelines","Пайплайны")),
                        ] {
                            ui.selectable_value(&mut self.clear_kind, kind, label);
                        }
                    });
                    ui.add_space(7.0);
                    ui.horizontal(|ui| {
                        if ui.button(tr(ru, "Cancel", "Отмена")).clicked() {
                            self.confirm_clear = false;
                        }
                        if ui.add_enabled(!busy && !self.scanning && self.valid, primary(tr(ru, "Clear cache", "Очистить кэш"))).clicked()
                            && let Some(prepared) = self.prepared.clone()
                        {
                            self.confirm_clear = false;
                            self.work(Work::Clear);
                            let kind = self.clear_kind;
                            self.task(ctx, move || Event::Clear(storage::clear_cache(&prepared.layout, kind)));
                        }
                    });
                });
            self.confirm_clear &= open;
        }
    }
}

fn heading(ui: &mut Ui, title: &str, description: &str) {
    ui.heading(RichText::new(title).strong());
    caption(ui, description);
    ui.add_space(10.0);
}

fn flag(value: Option<bool>, ru: bool) -> &'static str {
    match value {
        Some(true) => tr(ru, "Supported", "Поддерживается"),
        Some(false) => tr(ru, "Unavailable", "Недоступно"),
        None => tr(ru, "Unknown", "Неизвестно"),
    }
}

impl Launcher {
    fn overview(&mut self, ui: &mut Ui, ctx: &Context) {
        let ru = self.settings.russian;
        let idle = self.work.is_none();
        let launch_ready = self.ready();
        hero(ui, &self.banner);
        ui.add_space(5.0);
        ui.horizontal_top(|ui| {
            let reserved = 205.0;
            ui.allocate_ui_with_layout(
                vec2((ui.available_width() - reserved).max(120.0), 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    caption(ui, tr(ru, "ACTIVE PROFILE", "АКТИВНЫЙ ПРОФИЛЬ"));
                    ui.add(
                        Label::new(RichText::new(&self.profiles.active).size(23.0).strong())
                            .truncate(),
                    );
                    caption(
                        ui,
                        format!(
                            "{} · {} · {}",
                            self.settings.preset.label(),
                            self.settings.console.label(),
                            if self.warp() { "WARP" } else { "D3D12" }
                        ),
                    );
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(idle, Button::new(tr(ru, "Auto Configure", "Автонастройка")))
                    .clicked()
                {
                    self.detect(ctx, true);
                }
                if self.undo.is_some()
                    && ui
                        .add_enabled(idle, Button::new(tr(ru, "Undo", "Отменить")))
                        .clicked()
                    && let Some(previous) = self.undo.take()
                {
                    self.settings = previous;
                    self.why = false;
                    self.invalidate();
                }
            });
        });
        if self.why {
            caption(
                ui,
                format!(
                    "{} · {} · {}",
                    self.settings.preset.label(),
                    self.settings.console.label(),
                    tr(
                        ru,
                        "Automatic GPU paths and default overrides",
                        "Автовыбор графики и штатные параметры"
                    )
                ),
            );
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.strong(tr(ru, "Runtime", "Сборка runtime"));
                caption(
                    ui,
                    if self.settings.runtime.as_os_str().is_empty() {
                        tr(ru, "Choose an executable", "Выберите исполняемый файл")
                    } else {
                        runtime::build_name(
                            &self.settings.runtime,
                            self.prepared.as_ref().map(|p| &p.build),
                        )
                    },
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(tr(ru, "Game Setup", "Настройка игры")).clicked() {
                    self.page = Page::Setup;
                }
            });
        });
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.strong(tr(ru, "Shaders & pipelines", "Шейдеры и пайплайны"));
                let (status, color) = self.shader_status();
                status_line(ui, status, color);
                if let Some(report) = self.shader_report {
                    caption(
                        ui,
                        format!(
                            "{} {} · {} {}",
                            report.cached,
                            tr(ru, "cached", "в кэше"),
                            report.refused,
                            tr(ru, "unsupported", "отказов")
                        ),
                    );
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(tr(ru, "Manage", "Управлять")).clicked() {
                    self.page = Page::Shaders;
                }
            });
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let arrow = 42.0;
            let height = 50.0;
            let width = ui.available_width() - arrow - ui.spacing().item_spacing.x;
            let label = if self.work.is_some() {
                self.status().0
            } else {
                tr(ru, "Launch Game", "Запустить игру")
            };
            if launch_button(ui, vec2(width, height), label, launch_ready).clicked() {
                self.execute(ctx, Action::Launch);
            }
            launch_menu(
                ui,
                vec2(arrow, height),
                launch_ready,
                tr(ru, "Launch options", "Варианты запуска"),
                |ui| {
                    let can_prepare = self
                        .prepared
                        .as_ref()
                        .is_some_and(|p| p.build.shaders || p.build.warm);
                    let can_diagnose = self
                        .prepared
                        .as_ref()
                        .is_some_and(|p| p.build.diagnostics == Some(true));
                    for (enabled, action, label) in [
                        (
                            can_prepare,
                            Action::PrepareLaunch,
                            tr(
                                ru,
                                "Prepare Shaders & Launch",
                                "Подготовить шейдеры и запустить",
                            ),
                        ),
                        (
                            can_diagnose,
                            Action::Diagnostics,
                            tr(ru, "Launch with Diagnostics", "Запустить с диагностикой"),
                        ),
                    ] {
                        if ui.add_enabled(enabled, Button::new(label)).clicked() {
                            self.execute(ctx, action);
                            ui.close();
                        }
                    }
                    if ui
                        .button(tr(ru, "Copy Launch Command", "Копировать команду запуска"))
                        .clicked()
                        && let Some(prepared) = &self.prepared
                    {
                        ctx.copy_text(prepared.powershell());
                        ui.close();
                    }
                },
            );
        });
        ui.horizontal_wrapped(|ui| {
            let (status, color) = self.status();
            status_line(ui, status, color);
            if idle && !launch_ready {
                let (text, destination) = if self.settings.paths.game_dir.as_os_str().is_empty() {
                    (
                        tr(ru, "Select the game folder", "Укажите папку игры"),
                        Page::Setup,
                    )
                } else if self.settings.runtime.as_os_str().is_empty()
                    || self.is_development_build()
                {
                    (
                        tr(
                            ru,
                            "Select an optimized runtime",
                            "Выберите оптимизированную сборку",
                        ),
                        Page::Setup,
                    )
                } else if !self.complete_paths() {
                    (
                        tr(ru, "Configure storage paths", "Настройте пути хранилища"),
                        Page::Settings,
                    )
                } else {
                    (
                        tr(
                            ru,
                            "Review launch diagnostics",
                            "Откройте диагностику запуска",
                        ),
                        Page::Diagnostics,
                    )
                };
                if ui.link(text).clicked() {
                    self.page = destination;
                    if destination == Page::Settings {
                        self.settings_page = SettingsPage::Storage;
                    }
                }
            }
        });
        if let Some(error) = &self.initial_error {
            ui.colored_label(ERROR, error);
        }
        if let Some(run) = &self.last_run {
            ui.horizontal_wrapped(|ui| {
                let text = if run.failed {
                    format!(
                        "{} · 0x{:08X}",
                        tr(ru, "Last launch failed", "Ошибка последнего запуска"),
                        run.exception.unwrap_or(run.code as u32)
                    )
                } else {
                    format!(
                        "{} · {:.1} s",
                        tr(ru, "Last game session ended", "Прошлая сессия завершена"),
                        run.seconds
                    )
                };
                status_line(ui, &text, if run.failed { ERROR } else { MUTED });
                if run.failed
                    && self.good.is_some()
                    && ui
                        .link(tr(
                            ru,
                            "Restore known good",
                            "Восстановить рабочую конфигурацию",
                        ))
                        .clicked()
                {
                    self.confirm_restore = true;
                }
            });
        }
    }

    fn shader_status(&self) -> (&'static str, Color32) {
        let ru = self.settings.russian;
        if matches!(self.work, Some(Work::Run(Job::Shaders | Job::Warm))) {
            return (tr(ru, "Preparing", "Подготовка"), AMBER);
        }
        if self.preparation_failed {
            return (tr(ru, "Preparation failed", "Ошибка подготовки"), ERROR);
        }
        if self.shader_report.is_some_and(|report| report.refused > 0)
            || self
                .warm_report
                .is_some_and(|(_, refused, crashed)| refused > 0 || crashed > 0)
        {
            return (tr(ru, "Partially supported", "Частичная поддержка"), AMBER);
        }
        if self.warm_report.is_some() {
            return (
                tr(
                    ru,
                    "Pipeline warming completed",
                    "Прогрев пайплайнов завершён",
                ),
                GREEN,
            );
        }
        if self.shader_report.is_some() {
            return (
                tr(
                    ru,
                    "Shader translation completed",
                    "Трансляция шейдеров завершена",
                ),
                GREEN,
            );
        }
        if matches!(self.cache_check, Some(runtime::CacheCheck::Different)) {
            return (tr(ru, "Cache incompatible", "Другой ключ кэша"), AMBER);
        }
        if matches!(self.cache_check, Some(runtime::CacheCheck::Unavailable)) {
            return (
                tr(
                    ru,
                    "Cache identity unavailable",
                    "Runtime не сообщает ключ кэша",
                ),
                AMBER,
            );
        }
        (tr(ru, "Not prepared", "Подготовка не подтверждена"), MUTED)
    }

    pub(super) fn graphics(&mut self, ui: &mut Ui, busy: bool) {
        let ru = self.settings.russian;
        let previous = self.settings.console;
        ui.horizontal_wrapped(|ui| {
            ui.strong(tr(ru, "Console", "Консоль"));
            ui.add_enabled_ui(!busy, |ui| {
                for model in [Console::SeriesS, Console::SeriesX] {
                    ui.selectable_value(&mut self.settings.console, model, model.label());
                }
            });
        })
        .response
        .on_hover_text(tr(
            ru,
            "Series S is the recommended starting profile.",
            "Начальный профиль — Series S.",
        ));
        if self.settings.console != previous {
            self.settings.preset = Preset::Custom;
            self.persist_preferences();
        }
        if self.warp() {
            ui.colored_label(
                AMBER,
                tr(
                    ru,
                    "WARP override enabled.",
                    "Включено переопределение WARP.",
                ),
            );
        }
        ui.horizontal_wrapped(|ui| {
            let key = runtime::WINDOW_LIMIT;
            let old = self
                .settings
                .overrides
                .get(key)
                .cloned()
                .unwrap_or_default();
            let mut selected = old.clone();
            ui.strong(tr(ru, "Game window size limit", "Предел размера окна игры"))
                .on_hover_text(tr(
                    ru,
                    "Internal rendering resolution stays the same.",
                    "Внутреннее разрешение рендеринга сохраняется.",
                ));
            ui.add_enabled_ui(!busy, |ui| {
                ComboBox::from_id_salt(key)
                    .selected_text(if old.is_empty() {
                        tr(ru, "Fit desktop", "По размеру экрана")
                    } else {
                        &old
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut selected,
                            String::new(),
                            tr(ru, "Fit desktop", "По размеру экрана"),
                        );
                        for &value in runtime::WINDOW_LIMITS {
                            ui.selectable_value(
                                &mut selected,
                                value.to_owned(),
                                value.replace('x', " × "),
                            );
                        }
                    });
            });
            if selected != old {
                if selected.is_empty() {
                    self.settings.overrides.remove(key);
                } else {
                    self.settings.overrides.insert(key.into(), selected);
                }
                self.settings.preset = Preset::Custom;
                self.persist_preferences();
            }
        });
    }

    pub(super) fn compatibility(&mut self, ui: &mut Ui, ctx: &Context) {
        let ru = self.settings.russian;
        heading(
            ui,
            tr(ru, "Compatibility", "Совместимость"),
            tr(
                ru,
                "Capabilities queried from the default Direct3D 12 adapter",
                "Возможности адаптера Direct3D 12 по умолчанию",
            ),
        );

        if let Some(system) = &self.system {
            ui.horizontal_wrapped(|ui| {
                if let Some(cpu) = &self.cpu {
                    ui.strong(cpu);
                }
                caption(
                    ui,
                    format!(
                        "{} / {}",
                        system.cores.map_or("?".into(), |n| n.to_string()),
                        system.threads
                    ),
                );
                if let Some((total, free)) = system.memory {
                    caption(
                        ui,
                        format!(
                            "RAM {} / {} {}",
                            storage::size(free),
                            storage::size(total),
                            tr(ru, "available", "доступно")
                        ),
                    );
                }
            });
        }
        if ui
            .add_enabled(
                self.gpu.is_some() && self.work.is_none(),
                Button::new(tr(ru, "Recheck hardware", "Перепроверить GPU")),
            )
            .clicked()
        {
            self.probe(ctx);
        }
        card(ui, |ui| match &self.gpu {
            None => {
                ui.spinner();
            }
            Some(Err(error)) => {
                ui.colored_label(ERROR, error.to_string());
            }
            Some(Ok(hw)) => {
                let vendor = match hw.vendor_id {
                    0x10de => "NVIDIA",
                    0x1002 => "AMD",
                    0x8086 => "Intel",
                    _ => "—",
                };
                let architecture = if hw.name.contains("GTX 1070") && hw.vendor_id == 0x10de {
                    "Pascal"
                } else if hw.rdna {
                    tr(ru, "RDNA (runtime heuristic)", "RDNA (эвристика runtime)")
                } else {
                    "—"
                };
                let mesh_disabled = self
                    .prepared
                    .as_ref()
                    .is_some_and(|p| p.overrides.contains_key("VICTORY_MESH_EXPANSION"));
                let intended = if self.warp() {
                    tr(ru, "WARP override", "Переопределён WARP")
                } else if hw.native_mesh {
                    "Native Mesh Pipeline"
                } else if mesh_disabled {
                    tr(ru, "Mesh Expansion disabled", "Mesh Expansion отключён")
                } else {
                    "Mesh Expansion"
                };
                key_value(
                    ui,
                    tr(ru, "ADAPTER", "АДАПТЕР"),
                    RichText::new(&hw.name).strong(),
                );
                caption(
                    ui,
                    format!(
                        "Feature Level {} · UMA {} · DXR {}",
                        hw.feature_level,
                        flag(hw.uma, ru),
                        flag(hw.ray_tracing, ru)
                    ),
                );
                Grid::new("gpu features")
                    .num_columns(2)
                    .max_col_width(((ui.available_width() - 20.0) / 2.0).max(85.0))
                    .spacing([20.0, 9.0])
                    .show(ui, |ui| {
                        for (name, value) in [
                            (
                                tr(ru, "Vendor / architecture", "Производитель / архитектура"),
                                format!("{vendor} / {architecture}"),
                            ),
                            (
                                tr(ru, "Driver", "Драйвер"),
                                hw.driver.clone().unwrap_or_else(|| "—".into()),
                            ),
                            (
                                "Shader Model",
                                hw.shader_model
                                    .map_or("—".into(), |(a, b)| format!("{a}.{b}")),
                            ),
                            (
                                "Wave32 / Wave64",
                                hw.waves.map_or("—".into(), |(a, b)| {
                                    format!(
                                        "{} / {}  ({a}–{b})",
                                        flag(Some(a <= 32 && b >= 32), ru),
                                        flag(Some(a <= 64 && b >= 64), ru)
                                    )
                                }),
                            ),
                            ("Mesh Shaders", flag(hw.mesh, ru).into()),
                            ("Hardware Barycentrics", flag(hw.barycentrics, ru).into()),
                            (
                                tr(ru, "Expected mesh path", "Ожидаемый путь mesh"),
                                intended.into(),
                            ),
                        ] {
                            caption(ui, name);
                            ui.label(value);
                            ui.end_row();
                        }
                    });
                if hw.barycentrics == Some(false) {
                    ui.colored_label(AMBER, tr(ru, "Hardware barycentrics unavailable. Runtime can supply triangle inputs.", "Аппаратные барицентрики недоступны. Runtime может подставить входные данные треугольников."));
                }
                if !hw.native_mesh {
                    ui.colored_label(AMBER, tr(ru, "Native mesh shaders require both a hardware mesh tier and Shader Model 6.6.", "Для нативных mesh shaders нужны аппаратная поддержка и Shader Model 6.6."));
                }
                ui.separator();
                ui.strong(tr(
                    ru,
                    "Translator optimizations",
                    "Оптимизации транслятора",
                ));
                if let Some(p) = self
                    .prepared
                    .as_ref()
                    .filter(|p| p.same_revision(runtime::COMMIT) && !self.warp())
                {
                    let shader = p
                        .overrides
                        .get("VICTORY_SHADER_OPT")
                        .and_then(|text| text.parse::<u32>().ok())
                        .unwrap_or_else(|| hw.default_shader_options());
                    let float = p
                        .overrides
                        .get("VICTORY_RDNA_FLOAT")
                        .and_then(|text| text.parse::<u32>().ok())
                        .unwrap_or_else(|| hw.default_float_options());
                    ui.label(format!("VICTORY_SHADER_OPT={shader}   ·   WIDE Loads {}   ·   VICTORY_RDNA_FLOAT={float}", if shader & 64 != 0 { "ON" } else { "OFF" }));
                } else {
                    caption(
                        ui,
                        tr(
                            ru,
                            "Exact default masks require a matched runtime build on hardware.",
                            "Точные маски по умолчанию доступны для совпадающей аппаратной сборки runtime.",
                        ),
                    );
                }
            }
        });
        caption(
            ui,
            tr(
                ru,
                "Feature detection alone does not establish title compatibility.",
                "Поддержка аппаратных функций сама по себе не подтверждает совместимость игры.",
            ),
        );
    }

    pub(super) fn cache_page(&mut self, ui: &mut Ui, ctx: &Context) {
        let ru = self.settings.russian;
        let idle = self.work.is_none() && !self.scanning;
        heading(
            ui,
            tr(ru, "Storage", "Хранилище"),
            tr(
                ru,
                "Manage local data and cache locations",
                "Расположение локальных данных и кэша",
            ),
        );
        card(ui, |ui| {
            self.path_row(ui, ctx, Field::Cache, idle);
            self.path_row(ui, ctx, Field::Data, idle);
            self.path_row(ui, ctx, Field::Logs, idle);
            if let Some(system) = std::env::var_os("SystemDrive") {
                let root = PathBuf::from(system).join(std::path::MAIN_SEPARATOR_STR);
                if [
                    &self.settings.paths.cache_dir,
                    &self.settings.paths.data_dir,
                ]
                .iter()
                .any(|p| storage::runtime_path(p).starts_with(&root))
                {
                    ui.colored_label(AMBER, tr(ru,"Bulk data is on the system drive. Select an alternate directory if space is limited.",
                        "Объёмные данные размещены на системном диске. При нехватке места выберите другой каталог."));
                }
            }

            if ui
                .add_enabled(
                    idle && self.valid,
                    Button::new(tr(ru, "Back up saves…", "Резервная копия сохранений…")),
                )
                .clicked()
            {
                self.backup(ctx);
            }
            if !self.storage_detail.is_empty() {
                ui.add_space(6.0);
                Grid::new("storage-volumes")
                    .striped(true)
                    .spacing(vec2(18.0, 5.0))
                    .show(ui, |ui| {
                        for label in [
                            tr(ru, "Data", "Данные"),
                            tr(ru, "Size", "Размер"),
                            tr(ru, "Free on volume", "Свободно"),
                        ] {
                            ui.strong(label);
                        }
                        ui.end_row();
                        for detail in &self.storage_detail {
                            ui.label(detail.name)
                                .on_hover_text(detail.path.display().to_string());
                            ui.label(storage::size(detail.bytes));
                            ui.label(storage::size(detail.free));
                            ui.end_row();
                        }
                    });
            }
            if let Some(Err(error)) = &self.cache {
                ui.colored_label(AMBER, error.to_string());
            }
            if ui
                .add_enabled(idle, Button::new(tr(ru, "Refresh size", "Обновить размер")))
                .clicked()
            {
                self.refresh_cache(ctx);
            }
            if self.scanning {
                ui.spinner();
            }
        });
        card(ui, |ui| {
            ui.strong(tr(
                ru,
                "Clear derived shader data",
                "Очистка производных данных",
            ));
            let managed = self.valid
                && self
                    .prepared
                    .as_ref()
                    .is_some_and(|p| p.layout.managed_cache)
                && self
                    .cache
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .is_some_and(|c| c.managed);
            let label = if managed {
                tr(
                    ru,
                    "Clears shaders and pipelines. Saves and prepared images stay on disk.",
                    "Удаляются шейдеры и пайплайны. Сохранения и подготовленные образы остаются на диске.",
                )
            } else {
                tr(
                    ru,
                    "To enable clearing, validate a new empty cache directory managed by the launcher.",
                    "Для очистки проверьте новый пустой каталог кэша, которым будет управлять лаунчер.",
                )
            };
            caption(ui, label);
            if ui
                .add_enabled(
                    idle && managed,
                    Button::new(tr(ru, "Clear shader cache…", "Очистить кэш шейдеров…")),
                )
                .clicked()
            {
                self.confirm_clear = true;
            }
        });
        if let Some(err) = &self.error {
            ui.colored_label(ERROR, err);
        }
    }

    fn shaders(&mut self, ui: &mut Ui, ctx: &Context) {
        let ru = self.settings.russian;
        ui.heading(self.page.label(ru));
        let (status, color) = self.shader_status();
        status_line(ui, status, color);
        let ready = self.ready();
        let (shaders, warm, history, identity) = self
            .prepared
            .as_ref()
            .map(|p| {
                (
                    p.build.shaders,
                    p.build.warm,
                    p.has_pipeline_history(),
                    p.build.cache_info,
                )
            })
            .unwrap_or_default();
        let needs_shaders = shaders && self.shader_report.is_none();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    ready && (needs_shaders || warm && history),
                    primary(tr(
                        ru,
                        "Prepare Shaders & Pipelines",
                        "Подготовить шейдеры и пайплайны",
                    )),
                )
                .clicked()
            {
                self.execute(ctx, Action::Prepare);
            }
            if self.preparing
                && matches!(self.work, Some(Work::Run(Job::Shaders | Job::Warm)))
                && ui
                    .button(tr(ru, "Cancel preparation", "Отменить подготовку"))
                    .clicked()
            {
                self.cancel.store(true, Ordering::Relaxed);
            }
        });
        if matches!(self.work, Some(Work::Run(Job::Shaders | Job::Warm))) {
            self.job_progress(ui, ctx);
        }
        ui.separator();
        if let Some(report) = self.shader_report {
            ui.horizontal_wrapped(|ui| {
                key_value(
                    ui,
                    tr(ru, "Found", "Найдено"),
                    (report.cached + report.refused).to_string(),
                );
                key_value(ui, tr(ru, "Cached", "В кэше"), report.cached.to_string());
                key_value(
                    ui,
                    tr(ru, "Unsupported", "Отказы"),
                    report.refused.to_string(),
                );
                key_value(
                    ui,
                    tr(ru, "Translation time", "Время трансляции"),
                    format!("{:.1} s", report.seconds),
                );
            });
        }
        if let Some((attempted, refused, crashed)) = self.warm_report {
            let made = attempted.saturating_sub(refused);
            caption(
                ui,
                format!(
                    "{} · {made} / {refused} / {crashed}",
                    tr(
                        ru,
                        "Pipeline warming completed · built / refused / worker failures",
                        "Прогрев завершён · собрано / отказы / сбои процессов"
                    )
                ),
            );
        }
        if let Some((hits, misses)) = self.cache_counts {
            caption(
                ui,
                format!(
                    "{} · {hits} / {misses}",
                    tr(
                        ru,
                        "Last game: shader hits / misses",
                        "Последняя игра: попадания / промахи"
                    )
                ),
            );
        }
        caption(
            ui,
            if history {
                tr(
                    ru,
                    "Warming replays previously used pipeline records. New scenes can still need pipelines.",
                    "Прогрев использует историю обращений. В новых сценах могут понадобиться другие пайплайны.",
                )
            } else {
                tr(
                    ru,
                    "No pipeline history at this path. Record gameplay with Pipeline Book in Developer Tools.",
                    "Истории пайплайнов по этому пути нет. Включите Pipeline Book в инструментах и запустите игру.",
                )
            },
        );
        if let Some(Ok(cache)) = &self.cache {
            caption(
                ui,
                format!(
                    "{} · {} {}",
                    storage::size(cache.bytes),
                    storage::size(cache.free),
                    tr(ru, "free", "свободно")
                ),
            );
        }
        if matches!(
            self.cache_check,
            Some(runtime::CacheCheck::Missing | runtime::CacheCheck::Different)
        ) {
            caption(
                ui,
                tr(
                    ru,
                    "No preparation report for the current package and translation key.",
                    "Для выбранного пакета и ключа трансляции нет отчёта подготовки.",
                ),
            );
        }
        if !identity && self.valid {
            caption(
                ui,
                tr(
                    ru,
                    "This runtime supports manual preparation only.",
                    "Для этой сборки доступна ручная подготовка.",
                ),
            );
        }
        if ui
            .add_enabled(
                self.work.is_none() && identity,
                Checkbox::new(
                    &mut self.settings.precompile,
                    tr(
                        ru,
                        "Prepare shaders before launch when needed",
                        "Подготавливать шейдеры перед запуском при необходимости",
                    ),
                ),
            )
            .changed()
        {
            self.persist_preferences();
        }
        if self.first_run && !self.settings.precompile && identity {
            caption(
                ui,
                tr(
                    ru,
                    "Optional for your first launch. Preparation can take several minutes.",
                    "Можно включить перед первым запуском. Подготовка может занять несколько минут.",
                ),
            );
        }
        CollapsingHeader::new(tr(ru, "Advanced cache actions", "Дополнительные действия")).show(
            ui,
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (enabled, action, label) in [
                        (
                            shaders,
                            Action::Shaders,
                            tr(ru, "Precompile Shaders", "Компилировать шейдеры"),
                        ),
                        (
                            warm && history,
                            Action::Warm,
                            tr(ru, "Warm Pipeline Cache", "Прогреть кэш пайплайнов"),
                        ),
                    ] {
                        if ui
                            .add_enabled(ready && enabled, Button::new(label))
                            .clicked()
                        {
                            self.execute(ctx, action);
                        }
                    }
                    if ui
                        .add_enabled(
                            ready && identity,
                            Button::new(tr(ru, "Verify Cache", "Проверить ключ кэша")),
                        )
                        .clicked()
                    {
                        self.verify_cache(ctx);
                    }
                    if ui
                        .link(tr(ru, "Storage & safe cleanup", "Хранилище и очистка"))
                        .clicked()
                    {
                        self.settings_page = SettingsPage::Storage;
                        self.page = Page::Settings;
                    }
                });
            },
        );
        if let Some(error) = &self.error {
            ui.colored_label(ERROR, error);
        }
        if self
            .used
            .as_ref()
            .is_some_and(|(job, _)| *job != Job::Launch)
            && ui
                .link(tr(
                    ru,
                    "Translation & pipeline log",
                    "Журнал шейдеров и пайплайнов",
                ))
                .clicked()
        {
            self.page = Page::Diagnostics;
        }
    }

    fn job_progress(&self, ui: &mut Ui, ctx: &Context) {
        let live = self.live.lock().unwrap();
        if let Some((n, total)) = live.progress {
            ui.add(ProgressBar::new(n as f32 / total as f32).text(format!("{n} / {total}")));
        } else {
            ui.horizontal(|ui| {
                ui.spinner();
                caption(ui, format!("{} s", self.work_since.elapsed().as_secs()));
            });
        }
        if let Some(line) = live.lines.back() {
            caption(ui, line);
        }
        ctx.request_repaint_after(Duration::from_millis(300));
    }
}
