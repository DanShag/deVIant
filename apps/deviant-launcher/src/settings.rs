use super::*;

impl Launcher {
    pub(super) fn path_row(&mut self, ui: &mut Ui, ctx: &Context, field: Field, idle: bool) {
        let ru = self.settings.russian;
        let (en, rus) = field.label();
        ui.push_id(field as u8, |ui| {
            ui.label(RichText::new(tr(ru, en, rus)).strong());
            ui.horizontal(|ui| {
                let path = field.value(&self.settings);
                let label = if path.as_os_str().is_empty() {
                    tr(ru, "Not selected", "Не выбрано").to_owned()
                } else {
                    path_text(path)
                };
                let response = ui.add_sized(
                    [(ui.available_width() - 112.0).max(85.0), 24.0],
                    Label::new(RichText::new(&label).monospace().color(MUTED))
                        .halign(Align::Min)
                        .truncate(),
                );
                response.on_hover_text(&label);
                if ui
                    .add_enabled(idle, Button::new(tr(ru, "Browse…", "Обзор…")))
                    .clicked()
                {
                    self.pick(ctx, field);
                }
            });
        });
    }

    pub(super) fn settings(&mut self, ui: &mut Ui, ctx: &Context, busy: bool) {
        let ru = self.settings.russian;
        ui.heading(
            RichText::new(if self.first_run {
                tr(ru, "First-time setup", "Первоначальная настройка")
            } else {
                tr(ru, "Settings", "Настройки")
            })
            .strong(),
        );
        caption(
            ui,
            tr(
                ru,
                "Choose your game package, runtime and separate storage locations.",
                "Выберите папку игры, сборку runtime и раздельные каталоги данных.",
            ),
        );
        ui.add_space(9.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !busy,
                    primary(tr(ru, "Validate and save", "Проверить и сохранить")),
                )
                .clicked()
            {
                self.validate(ctx);
            }
            if ui
                .add_enabled(!busy, Button::new(tr(ru, "Auto Detect", "Автопоиск")))
                .clicked()
            {
                self.detect(ctx);
            }
            if ui
                .add_enabled(
                    !busy && self.prepared.is_some(),
                    Button::new(tr(ru, "Go to Overview", "Перейти в Обзор")),
                )
                .clicked()
            {
                self.page = Page::Overview;
            }
        });
        if let Some(error) = &self.initial_error {
            ui.colored_label(ERROR, error);
        }
        if let Some(error) = &self.error {
            ui.colored_label(ERROR, error);
        }
        if let Some(p) = &self.prepared {
            ui.colored_label(
                GREEN,
                format!(
                    "{} · {} {} · {} {}",
                    tr(ru, "Configuration validated", "Конфигурация проверена"),
                    storage::size(p.layout.cache_free),
                    tr(ru, "free for cache", "для кэша"),
                    storage::size(p.layout.data_free),
                    tr(ru, "free for data", "для данных")
                ),
            );
            if let Some(newer) = &p.newer {
                ui.colored_label(
                    AMBER,
                    format!(
                        "{} {}",
                        tr(ru, "Newer runtime found:", "Найдена сборка новее:"),
                        path_text(newer)
                    ),
                );
            }
        }
        card(ui, |ui| {
            self.path_row(ui, ctx, Field::Game, !busy);
            caption(
                ui,
                tr(
                    ru,
                    "Select a compatible game package obtained legally from your own copy.",
                    "Выберите совместимый пакет игры, легально полученный из своей копии.",
                ),
            );
            ui.separator();
            self.path_row(ui, ctx, Field::Runtime, !busy);
            if !self.candidates.is_empty() {
                ui.add_enabled_ui(!busy, |ui| {
                    let mut selected = None;
                    ComboBox::from_id_salt("local-runtime")
                        .selected_text(tr(ru, "Detected builds", "Найденные сборки"))
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            for candidate in &self.candidates {
                                if ui
                                    .selectable_label(
                                        &self.settings.runtime == candidate,
                                        path_text(candidate),
                                    )
                                    .clicked()
                                {
                                    selected = Some(candidate.clone());
                                }
                            }
                        });
                    if let Some(path) = selected {
                        self.settings.runtime = path;
                        self.invalidate();
                        self.persist_preferences();
                    }
                });
            }
        });
        card(ui, |ui| {
            self.path_row(ui, ctx, Field::Cache, !busy && !self.scanning);
            self.path_row(ui, ctx, Field::Data, !busy);
            self.path_row(ui, ctx, Field::Logs, !busy);
            caption(
                ui,
                tr(
                    ru,
                    "An empty log path uses launcher-logs inside the data directory.",
                    "Если путь не выбран, логи пишутся в launcher-logs внутри каталога данных.",
                ),
            );
            if !self.settings.logs.as_os_str().is_empty()
                && ui
                    .add_enabled(
                        !busy,
                        Button::new(tr(
                            ru,
                            "Use default log directory",
                            "Каталог логов по умолчанию",
                        )),
                    )
                    .clicked()
            {
                self.settings.logs.clear();
                self.invalidate();
                self.persist_preferences();
            }
        });
        ui.add_enabled_ui(!busy, |ui| {
            card(ui, |ui| {
                self.profile(ui);
                ui.separator();
                let previous = (self.settings.russian, self.settings.behavior);
                Grid::new("preferences")
                    .num_columns(2)
                    .spacing([16., 8.])
                    .show(ui, |ui| {
                        ui.label(tr(ru, "Language", "Язык"));
                        ComboBox::from_id_salt("language")
                            .selected_text(if ru { "Русский" } else { "English" })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.settings.russian, false, "English");
                                ui.selectable_value(&mut self.settings.russian, true, "Русский");
                            });
                        ui.end_row();
                        ui.label(tr(ru, "While the game runs", "Во время игры"));
                        let behavior = |value| {
                            if value == Behavior::Minimize {
                                tr(ru, "Minimize until exit", "Свернуть до выхода")
                            } else {
                                tr(ru, "Keep launcher open", "Оставить окно открытым")
                            }
                        };
                        ComboBox::from_id_salt("run-behavior")
                            .selected_text(behavior(self.settings.behavior))
                            .show_ui(ui, |ui| {
                                for value in [Behavior::Minimize, Behavior::KeepOpen] {
                                    ui.selectable_value(
                                        &mut self.settings.behavior,
                                        value,
                                        behavior(value),
                                    );
                                }
                            });
                        ui.end_row();
                    });
                if previous != (self.settings.russian, self.settings.behavior) {
                    self.persist_preferences();
                }
            })
        });
        self.releases(ui, ctx);
    }

    fn releases(&mut self, ui: &mut Ui, ctx: &Context) {
        let ru = self.settings.russian;
        card(ui, |ui| {
            ui.strong(tr(ru, "Updates", "Обновления"));
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        !self.checking_updates,
                        Button::new(tr(ru, "Check GitHub Releases", "Проверить GitHub Releases")),
                    )
                    .clicked()
                {
                    self.checking_updates = true;
                    self.update_result = None;
                    self.task(ctx, || Event::Releases(platform::check_releases()));
                }
                ui.hyperlink_to("GitHub Releases ↗", platform::RELEASES);
                if self.checking_updates {
                    ui.spinner();
                }
            });
            if let Some(result) = &self.update_result {
                match result {
                    Ok(Some(release)) => {
                        let state = match release.newer {
                            Some(true) => tr(ru, "Newer release", "Доступен новый релиз"),
                            Some(false) => tr(ru, "No newer version", "Более новой версии нет"),
                            None => tr(
                                ru,
                                "Version could not be compared",
                                "Не удалось сравнить версии",
                            ),
                        };
                        ui.label(format!(
                            "{state} · {}{}",
                            release.tag,
                            if release.prerelease {
                                " · Pre-release"
                            } else {
                                ""
                            }
                        ));
                    }
                    Ok(None) => {
                        caption(ui, tr(ru, "No public releases.", "Публичных релизов нет."));
                    }
                    Err(error) => {
                        ui.colored_label(ERROR, error.to_string());
                    }
                }
            }
        });
    }

    pub(super) fn advanced(&mut self, ui: &mut Ui, busy: bool) {
        let ru = self.settings.russian;
        ui.heading(RichText::new(tr(ru, "Advanced", "Расширенные настройки")).strong());
        caption(
            ui,
            tr(
                ru,
                "Overrides are passed only to the selected runtime process. Automatic entries use runtime defaults.",
                "Переопределения передаются только выбранному процессу runtime. В режиме «Авто» действуют его значения по умолчанию.",
            ),
        );
        ui.add_space(8.0);
        let mut changed = false;
        if ui
            .add_enabled(
                !busy && !self.settings.overrides.is_empty(),
                Button::new(tr(
                    ru,
                    "Reset all overrides",
                    "Сбросить все переопределения",
                )),
            )
            .clicked()
        {
            self.settings.overrides.clear();
            changed = true;
        }
        let diagnostics = self
            .known_diagnostics
            .as_ref()
            .is_some_and(|(path, supported)| *supported && *path == self.settings.runtime);
        for spec in runtime::OPTIONS {
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(spec.name).monospace().strong());
                    if spec.experimental {
                        ui.colored_label(
                            AMBER,
                            tr(
                                ru,
                                "Experimental override",
                                "Экспериментальное переопределение",
                            ),
                        );
                    }
                    if spec.diagnostics {
                        caption(ui, tr(ru, "Diagnostics build", "Диагностическая сборка"));
                    }
                });
                caption(ui, if ru { spec.ru } else { spec.en });
                ui.horizontal_wrapped(|ui| {
                    let old = self
                        .settings
                        .overrides
                        .get(spec.name)
                        .cloned()
                        .unwrap_or_default();
                    let mut current = old.clone();
                    ui.add_enabled_ui(
                        !busy && (!spec.diagnostics || diagnostics || !old.is_empty()),
                        |ui| {
                            ComboBox::from_id_salt(spec.name)
                                .selected_text(if current.is_empty() {
                                    tr(ru, "Automatic", "Авто")
                                } else {
                                    &current
                                })
                                .width(110.0)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut current,
                                        String::new(),
                                        tr(ru, "Automatic", "Авто"),
                                    );
                                    if !spec.diagnostics || diagnostics {
                                        for &value in spec.values {
                                            ui.selectable_value(&mut current, value.into(), value);
                                        }
                                    }
                                });
                        },
                    );
                    caption(
                        ui,
                        format!(
                            "{} {}   ·   {} {}",
                            tr(ru, "Default", "По умолчанию"),
                            spec.default,
                            tr(ru, "Overrides", "Значения"),
                            spec.values.join(" / ")
                        ),
                    );
                    if current != old {
                        if current.is_empty() {
                            self.settings.overrides.remove(spec.name);
                        } else {
                            self.settings.overrides.insert(spec.name.into(), current);
                        }
                        changed = true;
                    }
                });
            });
        }
        if changed {
            self.invalidate();
            self.persist_preferences();
        }
    }

    pub(super) fn diagnostics(&mut self, ui: &mut Ui, ctx: &Context) {
        let ru = self.settings.russian;
        ui.heading(RichText::new(tr(ru, "Diagnostics", "Диагностика")).strong());
        caption(
            ui,
            tr(
                ru,
                "Process output, launch settings and shareable evidence",
                "Вывод процесса, параметры запуска и публичный отчёт",
            ),
        );
        ui.add_space(9.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(tr(
                    ru,
                    "Copy report for GitHub",
                    "Скопировать отчёт для GitHub",
                ))
                .clicked()
            {
                ctx.copy_text(self.public_report());
                self.record(
                    tr(ru, "Public report copied.", "Публичный отчёт скопирован."),
                    false,
                );
            }
            if ui
                .add_enabled(
                    self.work.is_none(),
                    Button::new(tr(ru, "Export report…", "Экспортировать отчёт…")),
                )
                .clicked()
            {
                let report = self.public_report();
                let owner = self.owner;
                self.work(Work::Dialog);
                self.task(ctx, move || {
                    Event::Export((|| {
                        let Some(path) = platform::pick(Dialog::Report, owner)? else {
                            return Ok(false);
                        };
                        victory_core::ensure_outside_repo(&path)?;
                        storage::atomic(&path, report.as_bytes())?;
                        Ok(true)
                    })())
                });
            }
            let prepared = self
                .used
                .as_ref()
                .map(|(_, p)| p)
                .or(self.prepared.as_ref());
            if ui
                .add_enabled(
                    prepared.is_some(),
                    Button::new(tr(ru, "Open log folder", "Открыть папку логов")),
                )
                .clicked()
                && let Some(p) = prepared
                && let Err(error) = platform::open_folder(&p.layout.logs)
            {
                self.fail("log-folder", error);
            }
        });
        if let Some(error) = &self.error {
            ui.colored_label(ERROR, error);
        }
        card(ui, |ui| {
            ui.strong(tr(ru, "Process output", "Вывод процесса"));
            if let Some(exit) = &self.last_exit {
                ui.label(format!(
                    "{} · {:.1} s",
                    exit.status,
                    exit.elapsed.as_secs_f32()
                ));
                if exit.log_capped {
                    ui.colored_label(
                        AMBER,
                        tr(
                            ru,
                            "The local log reached the 16 MiB limit.",
                            "Локальный лог достиг лимита 16 МиБ.",
                        ),
                    );
                }
                if exit.log_failed {
                    ui.colored_label(
                        ERROR,
                        tr(
                            ru,
                            "Writing the local log failed.",
                            "Ошибка записи локального лога.",
                        ),
                    );
                }
            }
            {
                let live = self.live.lock().unwrap();
                if let Some(code) = live.title_exit {
                    ui.label(format!(
                        "{} {code}",
                        tr(ru, "Title exit code:", "Код завершения игры:")
                    ));
                }
                if let Some(code) = live.exception {
                    ui.colored_label(
                        ERROR,
                        format!(
                            "{} 0x{code:08X}",
                            tr(ru, "Unhandled exception", "Необработанное исключение")
                        ),
                    );
                }
                if live.revision != self.log_revision {
                    self.log_view = live
                        .lines
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join("\n");
                    self.log_revision = live.revision;
                }
            }
            if self.log_view.is_empty() {
                caption(
                    ui,
                    tr(ru, "No runtime output yet.", "Пока нет вывода runtime."),
                );
            } else {
                ScrollArea::vertical()
                    .id_salt("live")
                    .max_height(225.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.add(
                            TextEdit::multiline(&mut self.log_view.as_str())
                                .font(TextStyle::Monospace)
                                .desired_width(f32::INFINITY),
                        );
                    });
            }
            if matches!(self.work, Some(Work::Run(_))) {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        });
        card(ui, |ui| {
            ui.strong(tr(
                ru,
                "Effective launch configuration · local only",
                "Фактическая конфигурация запуска · локально",
            ));
            if let Some((job, config)) = &self.used {
                caption(
                    ui,
                    format!(
                        "{} · {} bytes",
                        config.title_build.as_deref().unwrap_or(tr(
                            ru,
                            "Unknown title build",
                            "Неизвестная версия игры"
                        )),
                        config.title_bytes
                    ),
                );

                ui.label(
                    RichText::new(format!("{:?} {:?}", config.executable, config.args(*job)))
                        .monospace(),
                );
                ui.label(RichText::new(config.env_display()).monospace());
            } else {
                caption(
                    ui,
                    tr(
                        ru,
                        "This section is populated after a process starts.",
                        "Данные появятся после запуска процесса.",
                    ),
                );
            }
        });
        if let Some(Ok(hw)) = &self.gpu {
            caption(ui, runtime::hardware_summary(hw));
        }
        if let Some(cpu) = &self.cpu {
            caption(ui, cpu);
        }
    }

    fn public_report(&self) -> String {
        let mut text = format!(
            "# deVIant diagnostics\n\nLauncher: {} ({})\nStage: {}\nAVX2: {}\n",
            env!("CARGO_PKG_VERSION"),
            runtime::COMMIT.unwrap_or("unknown"),
            self.stage,
            std::arch::is_x86_feature_detected!("avx2")
        );
        if let Some(cpu) = &self.cpu {
            let _ = writeln!(text, "CPU: {cpu}");
        }
        if let Some(Ok(hw)) = &self.gpu {
            let _ = writeln!(text, "GPU: {}", runtime::hardware_summary(hw));
        }
        if let Some((job, config)) = &self.used {
            let _ = writeln!(
                text,
                "Runtime: {}\nRuntime commit: {}\nDiagnostics build: {:?}\nOperation: {}\nConsole: {}",
                config.build.version.as_deref().unwrap_or("unknown"),
                config.build.commit.as_deref().unwrap_or("unknown"),
                config.build.diagnostics,
                job.name(),
                config.console.arg()
            );
            let _ = writeln!(
                text,
                "Title bytes: {}\nTitle BLAKE3: {}",
                config.title_bytes,
                config.title_hash.as_deref().unwrap_or("unknown")
            );
            let _ = writeln!(
                text,
                "VICTORY_CONFIG=<launcher-generated>\nVICTORY_GAME_DIR=<game>\nVICTORY_CACHE_DIR=<cache>\nVICTORY_DATA_DIR=<data>\nVICTORY_D3D12_WARP={}",
                config
                    .overrides
                    .get("VICTORY_D3D12_WARP")
                    .map_or("0", String::as_str)
            );
            for (key, value) in config
                .overrides
                .iter()
                .filter(|(k, _)| *k != "VICTORY_D3D12_WARP")
            {
                let _ = writeln!(text, "{key}={value}");
            }
            let live = self.live.lock().unwrap();
            let _ = writeln!(
                text,
                "D3D12 device reported ready: {}\nRuntime error lines: {}",
                live.renderer_ready, live.error_lines
            );
            if let Some(code) = live.exception {
                let _ = writeln!(text, "Unhandled exception: 0x{code:08X}");
            }
            if let Some(code) = live.title_exit {
                let _ = writeln!(text, "Title exit code: {code}");
            }
        }
        if let Some(exit) = &self.last_exit {
            let _ = writeln!(
                text,
                "Exit: {} · {:.1} s",
                exit.status,
                exit.elapsed.as_secs_f32()
            );
        }
        text
    }

    pub(super) fn about(&self, ui: &mut Ui) {
        let ru = self.settings.russian;
        card(ui, |ui| {
            logo(ui, &self.logo, 230.0);
            ui.heading("Xbox Series Compatibility Layer");
            caption(
                ui,
                tr(
                    ru,
                    "Experimental Pre-release",
                    "Экспериментальный предварительный выпуск",
                ),
            );
            ui.separator();
            key_value(
                ui,
                tr(ru, "LAUNCHER VERSION", "ВЕРСИЯ ЛАУНЧЕРА"),
                env!("CARGO_PKG_VERSION"),
            );
            key_value(ui, "GIT COMMIT", runtime::COMMIT.unwrap_or("—"));
            ui.label(tr(ru, "deVIant is a fork of VIctory focused on graphics compatibility and performance. Thanks to Marvisak and the upstream contributors.",
                "deVIant — форк VIctory, ориентированный на графическую совместимость и производительность. Спасибо Marvisak и разработчикам upstream."));
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink_to("deVIant ↗", platform::REPOSITORY);
                ui.hyperlink_to("VIctory ↗", "https://github.com/Marvisak/VIctory");
                ui.hyperlink_to(
                    tr(ru, "Documentation ↗", "Документация ↗"),
                    "https://github.com/DanShag/deVIant/blob/main/docs/deviant-launcher.md",
                );
                ui.hyperlink_to(
                    "GPL-3.0-or-later ↗",
                    "https://github.com/DanShag/deVIant/blob/main/LICENSE",
                );
            });
        });
    }
}
