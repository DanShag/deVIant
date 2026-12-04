use eframe::egui::{self, *};

pub const BG: Color32 = Color32::from_rgb(19, 20, 24);
pub const SIDEBAR: Color32 = Color32::from_rgb(24, 25, 30);
pub const SURFACE: Color32 = Color32::from_rgb(29, 30, 36);
pub const BORDER: Color32 = Color32::from_rgb(49, 51, 60);
pub const TEXT: Color32 = Color32::from_rgb(234, 235, 239);
pub const MUTED: Color32 = Color32::from_rgb(179, 183, 197);
pub const PINK: Color32 = Color32::from_rgb(247, 0, 113);
pub const GREEN: Color32 = Color32::from_rgb(126, 213, 170);
pub const AMBER: Color32 = Color32::from_rgb(245, 188, 118);
pub const ERROR: Color32 = Color32::from_rgb(255, 139, 151);

pub fn install(ctx: &Context) {
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = vec2(8.0, 6.0);
    style.spacing.button_padding = vec2(10.0, 5.0);
    style.spacing.interact_size.y = 31.0;
    style.spacing.scroll = egui::style::ScrollStyle::floating();
    for (role, size) in [
        (TextStyle::Small, 12.0),
        (TextStyle::Body, 14.0),
        (TextStyle::Button, 13.0),
        (TextStyle::Heading, 26.0),
    ] {
        style.text_styles.insert(role, FontId::proportional(size));
    }
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::monospace(12.0));
    let v = &mut style.visuals;
    v.panel_fill = BG;
    v.window_fill = SURFACE;
    v.extreme_bg_color = BG;
    v.faint_bg_color = SURFACE;
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = Color32::from_rgb(95, 29, 61);
    v.selection.stroke = Stroke::new(1.0_f32, PINK);
    v.hyperlink_color = Color32::from_rgb(255, 119, 170);
    v.warn_fg_color = AMBER;
    v.error_fg_color = ERROR;
    v.window_corner_radius = CornerRadius::same(7);
    v.menu_corner_radius = CornerRadius::same(5);
    for (state, fill, border) in [
        (&mut v.widgets.noninteractive, SURFACE, BORDER),
        (
            &mut v.widgets.inactive,
            Color32::from_rgb(36, 38, 45),
            BORDER,
        ),
        (&mut v.widgets.hovered, Color32::from_rgb(45, 47, 57), MUTED),
        (&mut v.widgets.active, Color32::from_rgb(61, 43, 58), PINK),
        (&mut v.widgets.open, SURFACE, MUTED),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0_f32, border);
        state.fg_stroke = Stroke::new(1.0_f32, TEXT);
        state.corner_radius = CornerRadius::same(5);
        state.expansion = 0.0;
    }
    ctx.set_style(style);

    let fonts = [
        ("segoe", "segoeui.ttf", FontFamily::Proportional),
        ("consolas", "consola.ttf", FontFamily::Monospace),
    ];
    let system = std::env::var_os("SystemRoot").map(std::path::PathBuf::from);
    let mut def = FontDefinitions::default();
    for (name, filename, family) in fonts {
        if let Some(bytes) = system
            .as_ref()
            .and_then(|root| std::fs::read(root.join("Fonts").join(filename)).ok())
        {
            def.font_data
                .insert(name.into(), FontData::from_owned(bytes).into());
            def.families
                .entry(family)
                .or_default()
                .insert(0, name.into());
        }
    }
    ctx.set_fonts(def);
}

fn branding() -> anyhow::Result<([usize; 2], Vec<u8>)> {
    let source = include_bytes!("../../../docs/branding/banner.png");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(source));
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info()?;
    let mut bytes = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or_else(|| anyhow::anyhow!("branding image is too large"))?
    ];
    let frame = reader.next_frame(&mut bytes)?;
    let (width, height) = (frame.width as usize, frame.height as usize);
    anyhow::ensure!(
        (width, height, frame.color_type) == (1280, 640, png::ColorType::Rgba),
        "unexpected branding image layout"
    );
    bytes.truncate(frame.buffer_size());
    Ok(([width, height], bytes))
}

pub fn banner() -> anyhow::Result<ColorImage> {
    let (size, bytes) = branding()?;
    Ok(ColorImage::from_rgba_unmultiplied(size, &bytes))
}

pub fn wordmark() -> anyhow::Result<ColorImage> {
    let ([width, _], bytes) = branding()?;
    // Isolate the original white and pink artwork from the banner's dark
    // background. The crop excludes the tagline beneath the wordmark.
    let (x0, x1, y0, y1) = (269, 1009, 234, 383);
    let mut image = ColorImage::filled([x1 - x0, y1 - y0], Color32::TRANSPARENT);
    for y in y0..y1 {
        for x in x0..x1 {
            let at = (y * width + x) * 4;
            let [r, g, b, _] = bytes[at..at + 4].try_into().unwrap();
            let color = if g > 110 && r.abs_diff(g) < 44 && b.abs_diff(g) < 44 {
                Color32::from_white_alpha(g)
            } else if (503..687).contains(&x) && r > 112 && g < 75 && b < 155 {
                Color32::from_rgba_unmultiplied(PINK.r(), PINK.g(), PINK.b(), r.saturating_add(8))
            } else {
                Color32::TRANSPARENT
            };
            image[(x - x0, y - y0)] = color;
        }
    }
    Ok(image)
}

pub fn window_icon(mark: &ColorImage) -> egui::IconData {
    let mut rgba = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32 {
        for x in 0..32 {
            let color = if (2..30).contains(&x) && (5..27).contains(&y) {
                mark[(234 + (x - 2) * 184 / 28, (y - 5) * 149 / 22)]
            } else {
                Color32::TRANSPARENT
            };
            rgba.extend_from_slice(&color.to_srgba_unmultiplied());
        }
    }
    egui::IconData {
        rgba,
        width: 32,
        height: 32,
    }
}

pub fn logo(ui: &mut Ui, logo: &TextureHandle, width: f32) {
    ui.add(
        Image::new(logo)
            .fit_to_exact_size(vec2(width, width * 149.0 / 740.0))
            .alt_text("deVIant"),
    );
}

pub fn card(ui: &mut Ui, children: impl FnOnce(&mut Ui)) {
    Frame::new()
        .inner_margin(Margin::symmetric(0, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            children(ui);
        });
}

pub fn caption(ui: &mut Ui, value: impl Into<WidgetText>) {
    ui.label(value.into().color(MUTED).small());
}

pub fn key_value(ui: &mut Ui, key: &str, value: impl Into<WidgetText>) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        caption(ui, key);
        ui.label(value);
    });
}

pub fn nav(ui: &mut Ui, text: &str, active: bool) -> Response {
    let font = FontId::proportional(14.0);
    let galley = ui.painter().layout_no_wrap(text.into(), font, TEXT);
    let (rect, response) =
        ui.allocate_exact_size(vec2(galley.size().x + 25.0, 42.0), Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, ui.is_enabled(), active, text)
    });
    let color = if active {
        PINK
    } else if response.hovered() {
        TEXT
    } else {
        MUTED
    };
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect.shrink(2.0), 4, SURFACE);
    }
    let position = rect.center() - galley.size() / 2.0;
    let width = galley.size().x;
    ui.painter()
        .galley_with_override_text_color(position, galley, color);
    if active {
        ui.painter().rect_filled(
            Rect::from_center_size(rect.center_bottom() - vec2(0.0, 2.0), vec2(width, 2.0)),
            1,
            PINK,
        );
    }
    response
}

pub fn hero(ui: &mut Ui, texture: &TextureHandle) {
    let width = ui.available_width();
    let height = (width / 2.85).min(244.0);
    let crop = height / width;
    let middle = 0.465;
    ui.add(
        Image::new(texture)
            .fit_to_exact_size(vec2(width, height))
            .maintain_aspect_ratio(false)
            .uv(Rect::from_min_max(
                pos2(0.0, middle - crop),
                pos2(1.0, middle + crop),
            ))
            .corner_radius(6)
            .alt_text("deVIant — still in the game"),
    );
}

pub fn launch_button(ui: &mut Ui, size: Vec2, text: &str, enabled: bool) -> Response {
    ui.scope(|ui| {
        let v = ui.visuals_mut();
        for (state, color) in [
            (&mut v.widgets.inactive, Color32::from_rgb(195, 0, 82)),
            (&mut v.widgets.hovered, Color32::from_rgb(219, 0, 92)),
            (&mut v.widgets.active, Color32::from_rgb(169, 0, 71)),
            (&mut v.widgets.open, Color32::from_rgb(169, 0, 71)),
        ] {
            state.bg_fill = color;
            state.weak_bg_fill = color;
            state.bg_stroke = Stroke::NONE;
        }
        let button = Button::new(
            RichText::new(text)
                .size(20.0)
                .strong()
                .color(Color32::WHITE),
        )
        .min_size(size);
        ui.add_enabled(enabled, button)
    })
    .inner
}

pub fn launch_menu(
    ui: &mut Ui,
    size: Vec2,
    enabled: bool,
    label: &str,
    menu: impl FnOnce(&mut Ui),
) {
    let response = launch_button(ui, size, "", enabled).on_hover_text(label);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    let center = response.rect.center();
    ui.painter().add(Shape::line(
        vec![
            center + vec2(-4.0, -2.0),
            center + vec2(0.0, 2.0),
            center + vec2(4.0, -2.0),
        ],
        Stroke::new(1.5_f32, if enabled { Color32::WHITE } else { MUTED }),
    ));
    Popup::menu(&response).show(menu);
}
