use super::*;

impl eframe::App for Launcher {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.receive(ctx);
        let ru = self.settings.russian;
        let busy = self.work.is_some();
        let working = matches!(self.work, Some(Work::Run(_) | Work::Clear));
        if ctx.input(|i| i.viewport().close_requested()) && working {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }

        SidePanel::left("navigation")
            .exact_width(197.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(SIDEBAR)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(Margin::same(13)),
            )
            .show(ctx, |ui| {
                ui.add_space(13.0);
                ui.horizontal(|ui| {
                    ui.add_space(9.0);
                    logo(ui, &self.logo, 130.0);
                });
                ui.add_space(7.0);
                ui.horizontal(|ui| {
                    ui.add_space(9.0);
                    caption(ui, "Xbox Series Compatibility");
                });
                ui.add_space(17.0);
                ui.separator();
                ui.add_space(9.0);
                ui.spacing_mut().item_spacing.y = 4.0;
                for page in Page::ALL {
                    let (en, ru_label, icon) = page.description();
                    if nav(ui, tr(ru, en, ru_label), icon, self.page == page).clicked() {
                        self.page = page;
                        if page == Page::Cache && self.cache.is_none() {
                            self.refresh_cache(ctx);
                        }
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    caption(
                        ui,
                        format!("deVIant Launcher  {}", env!("CARGO_PKG_VERSION")),
                    );
                    ui.separator();
                });
            });

        TopBottomPanel::bottom("status")
            .frame(
                Frame::new()
                    .fill(SIDEBAR)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(Margin::symmetric(20, 7)),
            )
            .show(ctx, |ui| {
                let (status, color) = self.status();
                ui.horizontal(|ui| {
                    status_line(ui, status, color);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        caption(ui, self.settings.console.label());
                        ui.separator();
                        caption(ui, if self.warp() { "WARP" } else { "Direct3D 12" });
                    });
                });
            });

        CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(25, 20)),
            )
            .show(ctx, |ui| {
                ScrollArea::vertical()
                    .id_salt(self.page as u8)
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.page {
                        Page::Overview => self.overview(ui, ctx),
                        Page::Graphics => self.graphics(ui, busy),
                        Page::Compatibility => self.compatibility(ui, ctx),
                        Page::Cache => self.cache_page(ui, ctx),
                        Page::Diagnostics => self.diagnostics(ui, ctx),
                        Page::Advanced => self.advanced(ui, busy),
                        Page::Settings => self.settings(ui, ctx, busy),
                        Page::About => self.about(ui),
                    });
            });

        if self.confirm_clear {
            let mut open = true;
            Window::new(tr(ru, "Clear shader cache?", "Очистить кэш шейдеров?")).collapsible(false).resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO).default_width(385.0).open(&mut open).show(ctx, |ui| {
                    ui.label(tr(ru, "This deletes translated shaders and cached pipelines. Future runs may compile them again.",
                        "Будут удалены переведённые шейдеры и кэш пайплайнов. При следующем запуске они могут компилироваться заново."));
                    ui.add_space(7.0);
                    ui.horizontal(|ui| {
                        if ui.button(tr(ru, "Cancel", "Отмена")).clicked() {
                            self.confirm_clear = false;
                        }
                        if ui.add_enabled(!busy && !self.scanning, primary(tr(ru, "Clear cache", "Очистить кэш"))).clicked()
                            && let Some(prepared) = self.prepared.clone()
                        {
                            self.confirm_clear = false;
                            self.work(Work::Clear);
                            self.task(ctx, move || Event::Clear(storage::clear_shaders(&prepared.layout)));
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
        ui.label(
            RichText::new(tr(ru, "Overview", "Обзор"))
                .size(19.0)
                .strong(),
        );
        ui.add_space(5.0);
        card(ui, |ui| {
            ui.add_space(6.0);
            logo(ui, &self.logo, 215.0);
            ui.add_space(1.0);
            ui.label(RichText::new("Xbox Series Compatibility Layer").size(17.0));
            caption(ui, tr(ru, "Experimental build", "Экспериментальная сборка"));
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(self.ready(), primary(tr(ru, "Launch", "Запустить")))
                    .clicked()
                {
                    self.execute(ctx, Job::Launch);
                }
                if ui
                    .add_enabled(
                        self.work.is_none(),
                        Button::new(tr(ru, "Open Game", "Выбрать игру")),
                    )
                    .clicked()
                {
                    self.pick(ctx, Field::Game);
                }
                if ui
                    .add_enabled(
                        self.work.is_none(),
                        Button::new(tr(ru, "Auto Detect", "Автопоиск")),
                    )
                    .clicked()
                {
                    self.detect(ctx);
                }
                if ui
                    .add_enabled(
                        self.work.is_none(),
                        Button::new(tr(ru, "Validate Configuration", "Проверить конфигурацию")),
                    )
                    .clicked()
                {
                    self.validate(ctx);
                }
            });
            if let Some(newer) = self.prepared.as_ref().and_then(|p| p.newer.as_ref()) {
                ui.colored_label(
                    AMBER,
                    format!(
                        "{} {}",
                        tr(ru, "Newer runtime found:", "Найдена сборка новее:"),
                        path_text(newer)
                    ),
                );
            }
            if self.first_run {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    caption(
                        ui,
                        tr(
                            ru,
                            "Choose the game, runtime and storage to finish first-time setup.",
                            "Выберите папку игры, сборку и каталоги для завершения настройки.",
                        ),
                    );
                    if ui.link(tr(ru, "Open setup", "Открыть мастер")).clicked() {
                        self.page = Page::Settings;
                    }
                });
            }
        });
        ui.add_space(5.0);
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                key_value(
                    ui,
                    tr(ru, "CONSOLE PROFILE", "ПРОФИЛЬ КОНСОЛИ"),
                    self.settings.console.label(),
                );
                ui.separator();
                key_value(
                    ui,
                    "API",
                    if self.warp() {
                        "Direct3D 12 · WARP"
                    } else {
                        "Direct3D 12"
                    },
                );
                ui.separator();
                let build = self
                    .prepared
                    .as_ref()
                    .and_then(|b| b.build.version.as_deref())
                    .unwrap_or("—");
                let commit = self
                    .prepared
                    .as_ref()
                    .and_then(|b| b.build.commit.as_deref())
                    .map_or("", |v| &v[..8]);
                key_value(ui, "RUNTIME", format!("{build} {commit}").trim());
            });
        });
        ui.add_space(5.0);
        if ui.available_width() >= 595.0 {
            ui.columns(2, |cols| {
                self.overview_hardware(&mut cols[0]);
                self.overview_activity(&mut cols[1]);
            });
        } else {
            self.overview_hardware(ui);
            self.overview_activity(ui);
        }
        if let Some(error) = &self.initial_error {
            ui.colored_label(ERROR, error);
            caption(
                ui,
                tr(
                    ru,
                    "Validation will save the repaired launcher settings.",
                    "Успешная проверка сохранит исправленные настройки.",
                ),
            );
        }
        if let Some(error) = &self.error {
            card(ui, |ui| {
                ui.colored_label(ERROR, error);
            });
        }
        if self.gpu.as_ref().is_some_and(Result::is_err) && !self.warp() {
            ui.colored_label(
                ERROR,
                tr(
                    ru,
                    "The default adapter could not open D3D12 FL 12.0.",
                    "На адаптере по умолчанию недоступен D3D12 FL 12.0.",
                ),
            );
        }
        if !std::arch::is_x86_feature_detected!("avx2") {
            ui.colored_label(
                ERROR,
                tr(
                    ru,
                    "The CPU does not expose AVX2, which the runtime requires.",
                    "Процессор не предоставляет AVX2, необходимый для runtime.",
                ),
            );
        }
    }

    fn overview_hardware(&mut self, ui: &mut Ui) {
        let ru = self.settings.russian;
        card(ui, |ui| {
            ui.strong(tr(ru, "Hardware", "Оборудование"));
            ui.separator();
            match &self.gpu {
                Some(Ok(hw)) => {
                    ui.label(RichText::new(&hw.name).strong());
                    caption(
                        ui,
                        format!("{} VRAM", storage::size(hw.dedicated_bytes as u64)),
                    );
                }
                Some(Err(error)) => {
                    ui.colored_label(ERROR, error.to_string());
                }
                None => {
                    ui.spinner();
                }
            }
            if let Some(cpu) = &self.cpu {
                caption(ui, cpu);
            }
            if ui
                .link(tr(ru, "Adapter capabilities", "Возможности адаптера"))
                .clicked()
            {
                self.page = Page::Compatibility;
            }
        });
    }

    fn overview_activity(&self, ui: &mut Ui) {
        let ru = self.settings.russian;
        card(ui, |ui| {
            ui.strong(tr(ru, "Recent Activity", "Последние события"));
            ui.separator();
            if self.activity.is_empty() {
                caption(ui, tr(ru, "No launcher activity yet.", "Журнал пока пуст."));
            }
            for (message, failed) in self.activity.iter().rev() {
                status_line(ui, message, if *failed { ERROR } else { MUTED });
            }
        });
    }

    fn graphics(&mut self, ui: &mut Ui, busy: bool) {
        let ru = self.settings.russian;
        heading(
            ui,
            tr(ru, "Graphics", "Графика"),
            tr(
                ru,
                "Console profile and host renderer",
                "Профиль консоли и рендерер",
            ),
        );
        ui.add_enabled_ui(!busy, |ui| {
            card(ui, |ui| self.profile(ui));
        });
        card(ui, |ui| {
            key_value(ui, tr(ru, "GRAPHICS API", "ГРАФИЧЕСКИЙ API"), "Direct3D 12");
            caption(
                ui,
                tr(
                    ru,
                    "The runtime detects the hardware path automatically. WARP is a diagnostic override in Advanced.",
                    "Runtime выбирает аппаратный путь автоматически. WARP можно включить для диагностики в расширенных настройках.",
                ),
            );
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
        });
        card(ui, |ui| {
            let key = runtime::WINDOW_LIMIT;
            let old = self
                .settings
                .overrides
                .get(key)
                .cloned()
                .unwrap_or_default();
            let mut selected = old.clone();
            ui.strong(tr(ru, "Game window size limit", "Предел размера окна игры"));
            caption(
                ui,
                tr(
                    ru,
                    "Internal rendering resolution stays the same.",
                    "Внутреннее разрешение рендеринга сохраняется.",
                ),
            );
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
                self.invalidate();
                self.persist_preferences();
            }
        });
    }

    pub(super) fn profile(&mut self, ui: &mut Ui) {
        let ru = self.settings.russian;
        ui.strong(tr(ru, "Xbox Series profile", "Профиль Xbox Series"));
        let previous = self.settings.console;
        ui.horizontal_wrapped(|ui| {
            for model in [Console::SeriesS, Console::SeriesX] {
                ui.selectable_value(&mut self.settings.console, model, model.label());
            }
        });
        if self.settings.console != previous {
            self.invalidate();
            self.persist_preferences();
        }
        caption(
            ui,
            tr(
                ru,
                "Series S is the recommended starting profile.",
                "Начальный профиль — Series S.",
            ),
        );
    }

    fn compatibility(&mut self, ui: &mut Ui, ctx: &Context) {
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

    fn cache_page(&mut self, ui: &mut Ui, ctx: &Context) {
        let ru = self.settings.russian;
        let idle = self.work.is_none() && !self.scanning;
        heading(
            ui,
            tr(ru, "Shader Cache", "Кэш шейдеров"),
            tr(
                ru,
                "Inspect, prepare and clear derived shader data",
                "Просмотр, подготовка и очистка производных данных",
            ),
        );
        card(ui, |ui| {
            self.path_row(ui, ctx, Field::Cache, idle);
            match &self.cache {
                Some(Ok(cache)) => {
                    ui.horizontal_wrapped(|ui| {
                        key_value(
                            ui,
                            tr(ru, "ACTUAL SIZE", "ФАКТИЧЕСКИЙ РАЗМЕР"),
                            storage::size(cache.bytes),
                        );
                        ui.separator();
                        key_value(
                            ui,
                            tr(ru, "FREE ON DISK", "СВОБОДНО НА ДИСКЕ"),
                            storage::size(cache.free),
                        );
                    });
                }
                Some(Err(error)) => {
                    ui.colored_label(AMBER, error.to_string());
                }
                None => {}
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
                "Prepare shaders and pipelines",
                "Подготовить шейдеры и пайплайны",
            ));
            caption(
                ui,
                tr(
                    ru,
                    "Warming uses pipelines recorded by previous runs with Pipeline Book enabled.",
                    "Для прогрева используются пайплайны, записанные при запуске с включённым Pipeline Book.",
                ),
            );
            let shaders = self.prepared.as_ref().is_some_and(|p| p.build.shaders);
            let warm = self.prepared.as_ref().is_some_and(|p| p.build.warm);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        self.ready() && shaders,
                        Button::new(tr(ru, "Precompile shaders", "Компилировать шейдеры")),
                    )
                    .clicked()
                {
                    self.execute(ctx, Job::Shaders);
                }
                if ui
                    .add_enabled(
                        self.ready() && warm,
                        Button::new(tr(ru, "Warm pipelines", "Прогреть пайплайны")),
                    )
                    .clicked()
                {
                    self.execute(ctx, Job::Warm);
                }
            });
            if matches!(self.work, Some(Work::Run(Job::Shaders | Job::Warm))) {
                self.job_progress(ui, ctx);
            }
        });
        card(ui, |ui| {
            ui.strong(tr(
                ru,
                "Clear derived shader data",
                "Очистка производных данных",
            ));
            let managed = self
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
