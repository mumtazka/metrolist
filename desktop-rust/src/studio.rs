use eframe::egui::{
    self, Align, Button, Color32, FontId, Frame, Layout, Margin, RichText, Sense, Stroke,
    TextStyle, Ui, Vec2,
};

use crate::{catalog::valid_artwork_url, theme};

pub fn configure(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.interaction.selectable_labels = false;
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(14.0));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(14.0));
    style
        .text_styles
        .insert(TextStyle::Heading, FontId::proportional(22.0));
    style.spacing.item_spacing = Vec2::new(8.0, 4.0);
    ctx.set_style(style);
    configure_fonts(ctx);
}

pub fn bold_family() -> egui::FontFamily {
    egui::FontFamily::Name("studio-bold".into())
}

fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let platform_fonts = if cfg!(windows) {
        let system = std::env::var_os("WINDIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| "C:/Windows".into())
            .join("Fonts");
        (
            std::fs::read(system.join("segoeui.ttf")).ok(),
            std::fs::read(system.join("segoeuib.ttf")).ok(),
        )
    } else {
        let read = |filename: &str| {
            ["/usr/share/fonts/noto", "/usr/share/fonts/truetype/noto"]
                .into_iter()
                .find_map(|dir| std::fs::read(std::path::Path::new(dir).join(filename)).ok())
        };
        (read("NotoSans-Regular.ttf"), read("NotoSans-Bold.ttf"))
    };
    if let Some(bytes) = platform_fonts.0 {
        fonts.font_data.insert(
            "studio-regular".into(),
            egui::FontData::from_owned(bytes).into(),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "studio-regular".into());
    }
    let mut bold = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    if let Some(bytes) = platform_fonts.1 {
        fonts.font_data.insert(
            "studio-bold".into(),
            egui::FontData::from_owned(bytes).into(),
        );
        bold.insert(0, "studio-bold".into());
    }
    fonts.families.insert(bold_family(), bold);
    ctx.set_fonts(fonts);
}

pub fn panel(fill: Color32, x: i8, y: i8) -> Frame {
    Frame::new()
        .fill(fill)
        .inner_margin(Margin::symmetric(x, y))
}

pub fn motion(ctx: &egui::Context, id: egui::Id, target: bool, duration: f32) -> f32 {
    ctx.animate_bool_with_time_and_easing(id, target, duration, |t| t * t * (3.0 - 2.0 * t))
}

pub fn motion_panel(
    ui: &mut Ui,
    full_size: Vec2,
    align: egui::Align2,
    margin: Vec2,
    progress: f32,
) -> Ui {
    let visible = ui.max_rect();
    let rect = align
        .align_size_within_rect(full_size, visible)
        .shrink2(margin);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    child.set_clip_rect(ui.clip_rect().intersect(visible));
    child.set_opacity(progress);
    child
}

pub fn heading(ui: &mut Ui, title: impl Into<String>, size: f32) {
    ui.label(RichText::new(title.into()).font(FontId::new(size, bold_family())));
}

pub fn eyebrow(ui: &mut Ui, title: &str) {
    let p = theme::palette(ui.ctx());
    ui.label(
        RichText::new(title)
            .font(FontId::new(11.0, bold_family()))
            .color(p.primary),
    );
}

pub fn clickable_row(ui: &mut Ui, height: f32, label: &str) -> (Ui, egui::Response) {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    if ui.is_rect_visible(rect) {
        let hover = motion(
            ui.ctx(),
            response.id.with("row-hover"),
            ui.rect_contains_pointer(rect) || response.has_focus(),
            0.16,
        );
        if hover > 0.0 {
            ui.painter()
                .rect_filled(rect, 8, theme::palette(ui.ctx()).high.gamma_multiply(hover));
        }
    }
    let child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(4.0, 0.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    (child, response)
}

pub fn rule(ui: &mut Ui) {
    let p = theme::palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        Stroke::new(1.0_f32, p.outline_variant.gamma_multiply(0.4)),
    );
}

fn download_icon(painter: &egui::Painter, center: egui::Pos2, color: Color32, hover: f32) {
    let drop = hover * (1.6 + 3.0 * (std::f32::consts::PI * hover).sin());
    let arrow = center + egui::vec2(0.0, drop);
    let stroke = Stroke::new(1.6_f32, color);
    let tip = arrow + egui::vec2(0.0, 3.0);
    painter.line_segment([arrow + egui::vec2(0.0, -7.0), tip], stroke);
    for side in [-4.0, 4.0] {
        painter.line_segment([arrow + egui::vec2(side, -1.0), tip], stroke);
    }
    painter.line_segment(
        [
            center + egui::vec2(-6.0, 8.0),
            center + egui::vec2(6.0, 8.0),
        ],
        stroke,
    );
}

fn control_icon(ui: &Ui, center: egui::Pos2, name: &str, color: Color32, hover: f32) {
    if name == "↓" {
        download_icon(ui.painter(), center, color, hover);
    } else {
        icon(ui.painter(), center, name, color);
    }
}

pub fn icon(painter: &egui::Painter, center: egui::Pos2, name: &str, color: Color32) {
    let stroke = Stroke::new(1.6_f32, color);
    let point = |x: f32, y: f32| center + egui::vec2(x, y);
    let line = |a, b| painter.line_segment([a, b], stroke);
    match name {
        "⌕" => {
            painter.circle_stroke(point(-1.5, -1.5), 4.5, stroke);
            line(point(2., 2.), point(6., 6.));
        }
        "‹" | "›" => {
            let direction = if name == "‹" { 1.0 } else { -1.0 };
            line(point(2.5 * direction, -5.5), point(-3.0 * direction, 0.0));
            line(point(-3.0 * direction, 0.0), point(2.5 * direction, 5.5));
        }
        "←" | "→" => {
            let d = if name == "←" { 1.0 } else { -1.0 };
            line(point(-6. * d, 0.), point(6. * d, 0.));
            line(point(-6. * d, 0.), point(-d, -5.));
            line(point(-6. * d, 0.), point(-d, 5.));
        }
        "previous" | "next" => {
            let d = if name == "next" { 1.0 } else { -1.0 };
            painter.add(egui::Shape::convex_polygon(
                vec![
                    point(-5.0 * d, -5.5),
                    point(4.0 * d, 0.0),
                    point(-5.0 * d, 5.5),
                ],
                color,
                Stroke::NONE,
            ));
            line(point(6.0 * d, -5.5), point(6.0 * d, 5.5));
        }
        "shuffle" => {
            painter.add(egui::Shape::line(
                vec![
                    point(-6., -4.),
                    point(-3., -4.),
                    point(3., 4.),
                    point(6., 4.),
                ],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![
                    point(-6., 4.),
                    point(-3., 4.),
                    point(3., -4.),
                    point(6., -4.),
                ],
                stroke,
            ));
            for y in [-4., 4.] {
                line(point(3.5, y - 2.5), point(6., y));
                line(point(3.5, y + 2.5), point(6., y));
            }
        }
        "repeat" | "repeat-one" => {
            painter.add(egui::Shape::line(
                vec![point(-5., -1.), point(-5., -4.), point(5., -4.)],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![point(5., 1.), point(5., 4.), point(-5., 4.)],
                stroke,
            ));
            line(point(2.5, -6.5), point(5., -4.));
            line(point(-2.5, 6.5), point(-5., 4.));
            if name == "repeat-one" {
                painter.text(
                    center,
                    egui::Align2::CENTER_CENTER,
                    "1",
                    FontId::proportional(7.0),
                    color,
                );
            }
        }
        "volume" | "mute" => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    point(-7., -2.5),
                    point(-4., -2.5),
                    point(0., -6.),
                    point(0., 6.),
                    point(-4., 2.5),
                    point(-7., 2.5),
                ],
                color,
                Stroke::NONE,
            ));
            if name == "mute" {
                line(point(3., -2.), point(7., 2.));
                line(point(3., 2.), point(7., -2.));
            } else {
                painter.add(egui::Shape::line(
                    vec![point(3., -4.), point(5., -2.), point(5., 2.), point(3., 4.)],
                    stroke,
                ));
            }
        }
        "info" => {
            painter.circle_stroke(center, 7.0, stroke);
            painter.circle_filled(point(0., -3.), 0.9, color);
            line(point(0., -0.5), point(0., 3.));
        }
        "queue" => {
            for y in [-4., 0., 4.] {
                line(point(-7., y), point(1., y));
            }
            line(point(6., -3.), point(6., 5.));
            painter.circle_filled(point(4.5, 5.), 1.7, color);
        }
        "lines" => {
            for (y, right) in [(-5.0, 6.0), (0.0, 3.0), (5.0, 5.0)] {
                line(point(-6., y), point(right, y));
            }
        }
        "trash" => {
            line(point(-6.0, -4.0), point(6.0, -4.0));
            line(point(-2.5, -7.0), point(2.5, -7.0));
            painter.add(egui::Shape::line(
                vec![
                    point(-4.5, -4.0),
                    point(-3.5, 6.0),
                    point(3.5, 6.0),
                    point(4.5, -4.0),
                ],
                stroke,
            ));
        }
        "edit" => {
            line(point(-5.0, 5.0), point(5.0, -5.0));
            line(point(-5.0, 5.0), point(-6.0, 6.0));
        }
        "word" => {
            line(point(-6.0, -5.0), point(6.0, -5.0));
            line(point(0.0, -5.0), point(0.0, 6.0));
            line(point(-3.0, 6.0), point(3.0, 6.0));
        }
        "record" => {
            painter.circle_stroke(point(0., 0.), 7.5, stroke);
            painter.circle_filled(point(0., 0.), 2.0, color);
            painter.circle_stroke(
                point(0., 0.),
                4.5,
                Stroke::new(1.0_f32, color.gamma_multiply(0.65)),
            );
        }
        "note" => {
            painter.add(egui::Shape::ellipse_filled(
                point(-3.5, 4.5),
                Vec2::new(3.6, 2.7),
                color,
            ));
            painter.rect_filled(
                egui::Rect::from_min_max(point(-1.4, -8.), point(1.3, 5.)),
                1,
                color,
            );
            painter.rect_filled(
                egui::Rect::from_min_max(point(0., -8.), point(6., -4.9)),
                1,
                color,
            );
        }
        "spectrum" => {
            for (x, h) in [(-6., 3.), (-3., 6.), (0., 8.), (3., 5.), (6., 3.)] {
                line(point(x, -h), point(x, h));
            }
        }
        "mini-player" | "storage" => {
            painter.rect_stroke(
                egui::Rect::from_min_max(point(-8., -6.), point(8., 6.)),
                2,
                stroke,
                egui::StrokeKind::Inside,
            );
            if name == "mini-player" {
                painter.rect_filled(
                    egui::Rect::from_min_max(point(1., 0.), point(6., 4.)),
                    1,
                    color,
                );
            } else {
                line(point(-7., 0.), point(7., 0.));
                painter.circle_filled(point(-4., -3.), 0.9, color);
                painter.circle_filled(point(-4., 3.), 0.9, color);
            }
        }
        "lyrics" => {
            painter.rect_filled(
                egui::Rect::from_min_max(point(-2.5, -7.), point(2.5, 2.)),
                3,
                color,
            );
            painter.add(egui::Shape::line(
                vec![
                    point(-5., 0.),
                    point(-4., 3.),
                    point(-2., 4.5),
                    point(2., 4.5),
                    point(4., 3.),
                    point(5., 0.),
                ],
                stroke,
            ));
            line(point(0., 4.5), point(0., 7.));
        }
        "heart-outline" => {
            painter.add(egui::Shape::closed_line(
                [
                    (-7., -2.),
                    (-6., -5.),
                    (-3., -6.),
                    (0., -3.5),
                    (3., -6.),
                    (6., -5.),
                    (7., -2.),
                    (5.5, 1.),
                    (0., 6.),
                    (-5.5, 1.),
                ]
                .map(|(x, y)| point(x, y))
                .to_vec(),
                stroke,
            ));
        }
        "playlist-add" => {
            for y in [-5., 0., 5.] {
                line(point(-8., y), point(0., y));
            }
            line(point(2., 1.), point(9., 1.));
            line(point(5.5, -2.5), point(5.5, 4.5));
        }
        "⌂" | "home-outline" => {
            let roof = [point(-8., -1.5), point(0., -8.), point(8., -1.5)];
            if name == "⌂" {
                painter.add(egui::Shape::convex_polygon(
                    vec![roof[0], roof[1], roof[2], point(8., 2.), point(-8., 2.)],
                    color,
                    Stroke::NONE,
                ));
                for (left, right) in [(-8., -2.5), (2.5, 8.)] {
                    painter.rect_filled(
                        egui::Rect::from_min_max(point(left, 1.), point(right, 8.)),
                        1,
                        color,
                    );
                }
            } else {
                painter.add(egui::Shape::closed_line(
                    vec![
                        roof[0],
                        roof[1],
                        roof[2],
                        point(8., 8.),
                        point(2.5, 8.),
                        point(2.5, 2.),
                        point(-2.5, 2.),
                        point(-2.5, 8.),
                        point(-8., 8.),
                    ],
                    stroke,
                ));
            }
        }
        "download-complete" => {
            line(point(-6., 0.), point(-2., 4.));
            line(point(-2., 4.), point(6., -5.));
        }
        "download-pending" => {
            painter.circle_stroke(center, 7.0, stroke);
            line(point(0., -4.), center);
            line(center, point(3., 2.));
        }
        "↓" => download_icon(painter, center, color, 0.0),
        "Ⅱ" => {
            for x in [-3.5, 3.5] {
                painter.rect_filled(
                    egui::Rect::from_min_max(point(x - 1.25, -7.0), point(x + 1.25, 7.0)),
                    1,
                    color,
                );
            }
        }
        "▶" => {
            painter.add(egui::Shape::convex_polygon(
                vec![point(-4.5, -7.0), point(7.0, 0.0), point(-4.5, 7.0)],
                color,
                Stroke::NONE,
            ));
        }
        "✦" => {
            for (dx, dy, size) in [(0.0, 1.0, 7.0), (6.0, -6.0, 3.0)] {
                let points = [
                    (0.0, -1.0),
                    (0.25, -0.25),
                    (1.0, 0.0),
                    (0.25, 0.25),
                    (0.0, 1.0),
                    (-0.25, 0.25),
                    (-1.0, 0.0),
                    (-0.25, -0.25),
                ];
                let points = points.map(|(x, y)| point(dx + x * size, dy + y * size));
                painter.add(egui::Shape::closed_line(points.to_vec(), stroke));
            }
        }
        "☾" => {
            let mut crescent = Vec::with_capacity(34);
            for index in 0..=16 {
                let angle = (0.28 + index as f32 / 16.0 * 1.44) * std::f32::consts::PI;
                crescent.push(point(angle.cos() * 8.0, angle.sin() * 8.0));
            }
            for index in 0..=16 {
                let angle = (1.32 - index as f32 / 16.0 * 0.64) * std::f32::consts::PI;
                crescent.push(point(5.0 + angle.cos() * 6.0, angle.sin() * 6.0));
            }
            painter.add(egui::Shape::closed_line(crescent, stroke));
        }
        "◉" => {
            painter.circle_stroke(center, 8.0, stroke);
            for (x, y) in [(-4.0, -1.5), (-0.5, -4.0), (3.5, -2.5), (-2.0, 3.5)] {
                painter.circle_filled(point(x, y), 1.25, color);
            }
        }
        "≡" => {
            for y in [-4., 0., 4.] {
                line(point(-6., y), point(6., y));
            }
        }
        _ => {
            painter.text(
                center,
                egui::Align2::CENTER_CENTER,
                name,
                FontId::proportional(17.0),
                color,
            );
        }
    }
}

pub fn play_button(
    ui: &mut Ui,
    palette: theme::Palette,
    size: f32,
    playing: bool,
    enabled: bool,
    circle: bool,
) -> bool {
    let label = if playing { "Pause" } else { "Play" };
    let (rect, response) = ui.allocate_exact_size(
        Vec2::splat(size),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    let fill = if !enabled {
        palette.highest
    } else if response.hovered() {
        palette.on_selected
    } else {
        palette.primary
    };
    ui.painter()
        .rect_filled(rect, if circle || !playing { 50 } else { 13 }, fill);
    let ink = if enabled {
        palette.on_primary
    } else {
        palette.muted.gamma_multiply(0.38)
    };
    if circle && playing {
        for x in [-5.0, 5.0] {
            let pill = egui::Rect::from_center_size(
                rect.center() + Vec2::new(x, 0.0),
                Vec2::new(4.0, 17.0),
            );
            ui.painter().rect_filled(pill, 2, ink);
        }
    } else {
        icon(
            ui.painter(),
            rect.center(),
            if playing { "Ⅱ" } else { "▶" },
            ink,
        );
    }
    response.on_hover_text(label).clicked()
}

pub fn transport_icon(
    ui: &mut Ui,
    name: &str,
    label: &str,
    size: f32,
    enabled: bool,
    selected: bool,
    badge: bool,
) -> bool {
    let p = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(
        Vec2::splat(size),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, selected, label)
    });
    let t = motion(
        ui.ctx(),
        response.id.with("transport-hover"),
        enabled && (response.hovered() || response.has_focus()),
        0.15,
    );
    if selected {
        ui.painter()
            .circle_filled(rect.center(), size * 0.5, p.selected);
    } else if badge || t > 0.0 {
        ui.painter().circle_filled(
            rect.center(),
            size * 0.5,
            p.high
                .gamma_multiply(if badge { 0.35 + t * 0.65 } else { t }),
        );
    }
    let tint = if selected {
        p.on_selected
    } else if enabled {
        p.muted
    } else {
        p.muted.gamma_multiply(0.38)
    };
    control_icon(ui, rect.center(), name, tint, t);
    response.on_hover_text(label).clicked()
}

/// Use egui for keyboard, pointer and accessibility, with a Material Expressive rail.
pub fn transport_slider(
    ui: &mut Ui,
    label: &str,
    value: &mut f64,
    max: f64,
    width: f32,
    on_release: bool,
) -> bool {
    let palette = theme::palette(ui.ctx());
    let enabled = max > 0.0 && max.is_finite();
    let safe_max = if enabled { max } else { 1.0 };
    let id = ui.id().with(label).with("transport-preview");
    let mut setting = (*value).clamp(0.0, safe_max);
    if on_release && let Some(preview) = ui.data(|data| data.get_temp::<f64>(id)) {
        setting = preview.clamp(0.0, safe_max);
    }
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().slider_width = width.max(12.0);
            ui.spacing_mut().interact_size.y = 24.0;
            let visuals = ui.visuals_mut();
            for widget in [
                &mut visuals.widgets.inactive,
                &mut visuals.widgets.hovered,
                &mut visuals.widgets.active,
                &mut visuals.widgets.noninteractive,
            ] {
                widget.bg_fill = Color32::TRANSPARENT;
                widget.fg_stroke = Stroke::NONE;
                widget.expansion = 0.0;
            }
            ui.add_enabled(
                enabled,
                egui::Slider::new(&mut setting, 0.0..=safe_max)
                    .show_value(false)
                    .smart_aim(false)
                    .trailing_fill(false)
                    .handle_shape(egui::style::HandleShape::Rect { aspect_ratio: 0.15 }),
            )
        })
        .inner;
    // Clicks, drags and the time tooltip use the same pixel-to-time mapping.
    let click = enabled
        && response.contains_pointer()
        && ui.input(|input| input.pointer.button_clicked(egui::PointerButton::Primary));
    let pointer = ui.input(|input| input.pointer.interact_pos());
    let range = response.rect.x_range().shrink(2.0);
    let value_at = |x| f64::from(egui::remap_clamp(x, range, 0.0..=1.0)) * safe_max;
    if (click || (on_release && enabled && (response.dragged() || response.drag_stopped())))
        && let Some(pointer) = pointer
    {
        setting = value_at(pointer.x);
        response.request_focus();
    }
    if on_release
        && enabled
        && (response.hovered() || response.dragged())
        && let Some(pointer) = pointer
    {
        let anchor = egui::pos2(pointer.x.clamp(range.min, range.max), response.rect.top());
        let mut tooltip =
            egui::Tooltip::always_open(ui.ctx().clone(), response.layer_id, response.id, anchor)
                .width(88.0);
        tooltip.popup = tooltip.popup.align(egui::RectAlign::TOP);
        tooltip.show(|ui| ui.label(crate::format_time(value_at(pointer.x))));
    }
    response.widget_info(|| egui::WidgetInfo::slider(enabled, setting, label));

    let center = response.rect.center();
    let track = egui::Rect::from_min_max(
        egui::pos2(response.rect.left(), center.y - 7.5),
        egui::pos2(response.rect.right(), center.y + 7.5),
    );
    let handle = egui::lerp(track.x_range(), (setting / safe_max) as f32)
        .clamp(track.left() + 2.0, track.right() - 2.0);
    let left_end = (handle - 7.0).max(track.left());
    let right_start = (handle + 7.0).min(track.right());
    let primary = if enabled {
        palette.primary
    } else {
        palette.muted.gamma_multiply(0.4)
    };
    if left_end > track.left() {
        ui.painter().rect_filled(
            egui::Rect::from_min_max(track.min, egui::pos2(left_end, track.bottom())),
            egui::CornerRadius {
                nw: 8,
                sw: 8,
                ne: 2,
                se: 2,
            },
            primary,
        );
    }
    if right_start < track.right() {
        ui.painter().rect_filled(
            egui::Rect::from_min_max(egui::pos2(right_start, track.top()), track.max),
            egui::CornerRadius {
                nw: 2,
                sw: 2,
                ne: 8,
                se: 8,
            },
            palette.highest,
        );
        if track.right() - right_start >= 12.0 {
            ui.painter()
                .circle_filled(egui::pos2(track.right() - 7.0, center.y), 2.0, primary);
        }
    }
    let thumb = egui::Rect::from_center_size(
        egui::pos2(handle, center.y),
        Vec2::new(
            if response.dragged() || response.has_focus() {
                3.0
            } else {
                4.0
            },
            19.0,
        ),
    );
    ui.painter().rect_filled(thumb, 2, primary);

    let mut commit = click || response.changed();
    if on_release && response.is_pointer_button_down_on() && !response.drag_stopped() {
        ui.data_mut(|data| data.insert_temp(id, setting));
        commit = false;
    } else if on_release {
        let old = ui.data_mut(|data| data.remove_temp::<f64>(id));
        commit |= enabled && response.drag_stopped() && old.is_some();
    }
    *value = setting;
    commit && enabled
}

pub fn queue_mark(painter: &egui::Painter, center: egui::Pos2, scale: f32, color: Color32) {
    let point = |x, y| center + egui::vec2(x, y) * scale;
    let stroke = Stroke::new(1.6 * scale, color);
    for y in [-4.0, 0.0, 4.0] {
        painter.line_segment([point(-7.0, y), point(0.0, y)], stroke);
    }
    painter.line_segment([point(5.0, -4.0), point(5.0, 4.5)], stroke);
    painter.line_segment([point(5.0, -4.0), point(8.0, -4.0)], stroke);
    painter.circle_filled(point(3.5, 4.5), 2.0 * scale, color);
}

pub fn playlist_toolbar_button(
    ui: &mut Ui,
    label: &str,
    glyph: &str,
    enabled: bool,
    primary: bool,
) -> egui::Response {
    let p = theme::palette(ui.ctx());
    let text = if primary { p.on_primary } else { p.primary };
    let response = ui.add_enabled(
        enabled,
        Button::new(
            RichText::new(format!("      {label}"))
                .family(bold_family())
                .color(text),
        )
        .fill(if primary {
            p.primary
        } else {
            Color32::TRANSPARENT
        })
        .stroke(if primary {
            Stroke::NONE
        } else {
            Stroke::new(1.0_f32, p.outline)
        })
        .corner_radius(7)
        .min_size(egui::vec2(if primary { 101.0 } else { 122.0 }, 40.0)),
    );
    icon(
        ui.painter(),
        response.rect.left_center() + egui::vec2(31.0, 0.0),
        glyph,
        if enabled {
            text
        } else {
            text.gamma_multiply(0.5)
        },
    );
    response
}

pub fn dialog_button(ui: &mut Ui, label: &str, enabled: bool, filled: bool) -> egui::Response {
    let p = theme::palette(ui.ctx());
    let fill = match (enabled, filled) {
        (true, true) => p.primary,
        (false, true) => p.highest,
        _ => Color32::TRANSPARENT,
    };
    let color = match (enabled, filled) {
        (true, true) => p.on_primary,
        (true, false) => p.primary,
        (false, _) => p.muted.gamma_multiply(0.75),
    };
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).strong().color(color))
            .fill(fill)
            .stroke(Stroke::NONE)
            .corner_radius(18)
            .min_size(egui::vec2(42.0, 36.0)),
    )
}

pub fn dialog_badge(ui: &mut Ui, glyph: &str, size: f32) {
    let p = theme::palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    ui.painter().rect_filled(rect, 12, p.selected);
    if glyph == "queue" {
        queue_mark(
            ui.painter(),
            rect.center(),
            if size >= 56.0 { 1.15 } else { 1.0 },
            p.primary,
        );
    } else {
        icon(ui.painter(), rect.center(), glyph, p.primary);
    }
}

pub fn playlist_field(
    ui: &mut Ui,
    name: &mut String,
    hint: &str,
    focus: bool,
    clear: bool,
) -> bool {
    let p = theme::palette(ui.ctx());
    let id = ui.id().with("playlist-title");
    let focused = focus || ui.memory(|m| m.has_focus(id));
    Frame::new()
        .fill(p.highest)
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(10, 9))
        .stroke(Stroke::new(
            1.0_f32,
            if focused {
                p.primary
            } else {
                p.outline_variant
            },
        ))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if clear {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::hover());
                    icon(ui.painter(), rect.center(), "♫", p.primary);
                }
                let reserve = if clear && !name.is_empty() { 32.0 } else { 0.0 };
                let response = ui.add_sized(
                    [ui.available_width() - reserve, 36.0],
                    egui::TextEdit::singleline(name)
                        .hint_text(hint)
                        .frame(false)
                        .id(id)
                        .char_limit(100),
                );
                if focus {
                    response.request_focus();
                }
                if clear && !name.is_empty() && action(ui, "×", "Clear playlist title").clicked() {
                    name.clear();
                    response.request_focus();
                }
                response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))
            })
            .inner
        })
        .inner
}

pub fn playlist_card(
    ui: &mut Ui,
    title: &str,
    subtitle: &str,
    artwork: impl FnOnce(&mut Ui, egui::Rect),
    action: impl FnOnce(&mut Ui),
) {
    let p = theme::palette(ui.ctx());
    Frame::new()
        .fill(p.highest)
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(36.0), egui::Sense::hover());
                artwork(ui, rect);
                ui.add_space(4.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    action(ui);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(RichText::new(title).strong()).truncate());
                        ui.add(
                            egui::Label::new(RichText::new(subtitle).color(p.muted).size(12.0))
                                .truncate(),
                        );
                    });
                });
            });
        });
}

pub fn action(ui: &mut Ui, icon_name: &str, label: &str) -> egui::Response {
    icon_button(ui, icon_name, label, true)
}

pub fn icon_button(ui: &mut Ui, name: &str, label: &str, enabled: bool) -> egui::Response {
    sized_icon_button(ui, name, label, enabled, 36.0)
}

pub fn track_button(ui: &mut Ui, icon: &str, label: &str, enabled: bool) -> egui::Response {
    sized_icon_button(ui, icon, label, enabled, 28.0)
}

fn sized_icon_button(
    ui: &mut Ui,
    name: &str,
    label: &str,
    enabled: bool,
    size: f32,
) -> egui::Response {
    let p = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(
        Vec2::splat(size),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    let hover = motion(
        ui.ctx(),
        response.id.with("icon-hover"),
        enabled && (response.hovered() || response.has_focus()),
        0.16,
    );
    if hover > 0.0 {
        ui.painter()
            .rect_filled(rect, 8, p.high.gamma_multiply(hover));
    }
    control_icon(
        ui,
        rect.center(),
        name,
        if enabled {
            p.muted
        } else {
            p.muted.gamma_multiply(0.38)
        },
        hover,
    );
    response.on_hover_text(label)
}

pub fn header_button(
    ui: &mut Ui,
    icon_name: &str,
    label: &str,
    enabled: bool,
    active: bool,
) -> bool {
    let p = theme::palette(ui.ctx());
    let size = if icon_name == "⌂" { 40.0 } else { 34.0 };
    let (rect, response) = ui.allocate_exact_size(
        Vec2::splat(size),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, active, label)
    });
    if active || (enabled && (response.hovered() || response.has_focus())) {
        ui.painter()
            .rect_filled(rect, 12, if active { p.selected } else { p.high });
    }
    let color = if active {
        p.primary
    } else if enabled {
        p.text
    } else {
        p.muted.gamma_multiply(0.38)
    };
    let glyph = if icon_name == "⌂" && !active {
        "home-outline"
    } else {
        icon_name
    };
    icon(ui.painter(), rect.center(), glyph, color);
    response.on_hover_text(label).clicked()
}

pub fn brand(ui: &mut Ui) {
    let p = theme::palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(Vec2::new(124.0, 38.0), Sense::hover());
    let badge =
        egui::Rect::from_center_size(rect.left_center() + Vec2::new(18.0, 0.0), Vec2::splat(29.0));
    ui.painter().rect_filled(badge, 7, p.primary);
    icon(ui.painter(), badge.center(), "note", p.on_primary);
    ui.painter().text(
        rect.left_center() + Vec2::new(42.0, 0.0),
        egui::Align2::LEFT_CENTER,
        "Metrolist",
        FontId::new(17.0, bold_family()),
        p.text,
    );
}

pub fn nav(ui: &mut Ui, icon: &str, label: &str, selected: bool, compact: bool) -> bool {
    let p = theme::palette(ui.ctx());
    let width = if compact { 42.0 } else { ui.available_width() };
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(width, if compact { 32.0 } else { 36.0 }),
        Sense::click(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label)
    });
    let fill = if selected {
        p.selected
    } else if response.hovered() {
        p.high
    } else {
        p.low
    };
    ui.painter()
        .rect_filled(rect, if compact { 8 } else { 9 }, fill);
    let center = egui::pos2(rect.left() + 19.0, rect.center().y);
    self::icon(
        ui.painter(),
        center,
        icon,
        if selected { p.on_selected } else { p.muted },
    );
    if compact {
        response.on_hover_text(label).clicked()
    } else {
        ui.painter().text(
            egui::pos2(rect.left() + 37.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            FontId::proportional(14.0),
            if selected { p.on_selected } else { p.text },
        );
        response.clicked()
    }
}

pub fn record(ui: &mut Ui) {
    let p = theme::palette(ui.ctx());
    let rect = ui.max_rect();
    let radius = rect.size().min_elem() * 0.38;
    ui.painter().rect_filled(
        rect,
        egui::CornerRadius {
            nw: 0,
            sw: 0,
            ne: 11,
            se: 11,
        },
        p.selected,
    );
    ui.painter()
        .circle_filled(rect.center(), radius, p.background);
    for groove in 1..=5 {
        ui.painter().circle_stroke(
            rect.center(),
            radius * (1.0 - groove as f32 * 0.115),
            Stroke::new(1.0_f32, p.outline_variant.gamma_multiply(0.4)),
        );
    }
    ui.painter()
        .circle_filled(rect.center(), radius * 0.31, p.primary);
    ui.painter()
        .circle_filled(rect.center(), radius * 0.043, p.background);
}

pub fn rounded_artwork(
    ui: &Ui,
    rect: egui::Rect,
    art: &egui::TextureHandle,
    radius: impl Into<egui::CornerRadius>,
) {
    let size = art.size_vec2();
    let ratio = rect.aspect_ratio() / (size.x / size.y);
    let offset = if ratio < 1.0 {
        Vec2::new((1.0 - ratio) / 2.0, 0.0)
    } else {
        Vec2::new(0.0, (1.0 - 1.0 / ratio) / 2.0)
    };
    let uv = egui::Rect::from_min_max(offset.to_pos2(), (Vec2::splat(1.0) - offset).to_pos2());
    ui.painter().add(
        egui::epaint::RectShape::filled(rect, radius, Color32::WHITE).with_texture(art.id(), uv),
    );
}

pub fn hero(
    ui: &mut Ui,
    song: Option<(&str, &str)>,
    art: Option<&egui::TextureHandle>,
    playing: Option<bool>,
) -> bool {
    let p = theme::palette(ui.ctx());
    let width = ui.available_width();
    let has_art = width >= 345.0;
    let height: f32 = if width < 520.0 { 176.0 } else { 218.0 };
    let art_width = height.min(width * 0.37);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    ui.painter().rect(
        rect,
        12,
        p.high,
        Stroke::new(1.0_f32, p.outline_variant.gamma_multiply(0.4)),
        egui::StrokeKind::Inside,
    );
    ui.painter().rect_filled(
        egui::Rect::from_min_size(
            rect.min + Vec2::new(1.0, 10.0),
            Vec2::new(3.0, height - 20.0),
        ),
        1,
        p.primary,
    );
    let content = egui::Rect::from_min_max(
        rect.min + Vec2::new(21.0, if height < 200.0 { 18.0 } else { 31.0 }),
        rect.max - Vec2::new(if has_art { art_width + 12.0 } else { 16.0 }, 0.0),
    );
    let mut content_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(content)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let pressed = content_ui
        .allocate_ui_with_layout(content.size(), Layout::left_to_right(Align::Center), |ui| {
            ui.vertical(|ui| {
                eyebrow(
                    ui,
                    if playing.is_some() {
                        "ON THE TURNTABLE"
                    } else if song.is_some() {
                        "FROM YOUR MIX"
                    } else {
                        "YOUR LISTENING DESK"
                    },
                );
                ui.add_space(5.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(song.map_or("Find your next track", |s| s.0))
                            .size(if width < 520.0 { 24.0 } else { 36.0 })
                            .strong(),
                    )
                    .truncate(),
                );
                if let Some((_, artist)) = song.filter(|(_, artist)| !artist.is_empty()) {
                    ui.add(egui::Label::new(RichText::new(artist).color(p.muted)).truncate());
                }
                ui.add_space(5.0);
                ui.add_sized(
                    [95.0, 36.0],
                    Button::new(
                        RichText::new(if playing == Some(true) {
                            "Ⅱ  Pause"
                        } else if song.is_some() {
                            "▶  Play"
                        } else {
                            "Find music"
                        })
                        .strong()
                        .color(p.on_primary),
                    )
                    .fill(p.primary)
                    .corner_radius(7),
                )
                .clicked()
            })
            .inner
        })
        .inner;
    if has_art {
        let artwork = egui::Rect::from_min_max(
            egui::pos2(rect.max.x - art_width, rect.min.y + 1.0),
            rect.max - Vec2::splat(1.0),
        );
        {
            let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(artwork));
            ui.set_clip_rect(artwork.intersect(ui.clip_rect()));
            if let Some(art) = art {
                rounded_artwork(
                    ui,
                    artwork,
                    art,
                    egui::CornerRadius {
                        nw: 0,
                        sw: 0,
                        ne: 11,
                        se: 11,
                    },
                );
            } else {
                record(ui);
            }
        }
    }
    pressed
}

#[derive(Default)]
pub struct Artwork {
    colors: Option<AlbumColors>,
    requested: Option<String>,
    pending: Option<std::sync::mpsc::Receiver<Option<DecodedArtwork>>>,
    texture: Option<egui::TextureHandle>,
    blurred: Option<egui::TextureHandle>,
    retry_after: Option<std::time::Instant>,
}

impl Artwork {
    pub fn colors_for(&self, url: Option<&str>) -> Option<AlbumColors> {
        self.colors.filter(|_| self.requested.as_deref() == url)
    }

    pub fn texture_for(&self, url: Option<&str>) -> Option<&egui::TextureHandle> {
        self.texture
            .as_ref()
            .filter(|_| self.requested.as_deref() == url)
    }

    pub fn update(
        &mut self,
        ctx: &egui::Context,
        url: Option<&str>,
    ) -> Option<&egui::TextureHandle> {
        self.update_inner(ctx, url, false, 440)
    }

    pub fn update_with_blur(&mut self, ctx: &egui::Context, url: Option<&str>) {
        self.update_inner(ctx, url, true, 440);
    }

    pub fn blurred_for(&self, url: Option<&str>) -> Option<&egui::TextureHandle> {
        self.blurred
            .as_ref()
            .filter(|_| self.requested.as_deref() == url)
    }

    pub fn is_loading(&self) -> bool {
        self.pending.is_some()
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(receiver) = &self.pending else {
            return;
        };
        let decoded = match receiver.try_recv() {
            Ok(decoded) => decoded,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
        };
        self.pending = None;
        if let Some(decoded) = decoded {
            self.colors = Some(decoded.colors);
            self.texture =
                Some(ctx.load_texture("cover-art", decoded.image, egui::TextureOptions::LINEAR));
            self.blurred = decoded
                .blurred
                .map(|image| ctx.load_texture("blurred-art", image, egui::TextureOptions::LINEAR));
        } else {
            self.retry_after = Some(std::time::Instant::now() + std::time::Duration::from_secs(15));
        }
    }

    fn update_inner(
        &mut self,
        ctx: &egui::Context,
        url: Option<&str>,
        blur: bool,
        size: u32,
    ) -> Option<&egui::TextureHandle> {
        self.poll(ctx);
        if self.requested.as_deref() != url {
            self.requested = url.map(str::to_owned);
            self.pending = None;
            self.texture = None;
            self.blurred = None;
            self.colors = None;
            self.retry_after = None;
        }
        if self.pending.is_none()
            && self.texture.is_none()
            && self
                .retry_after
                .is_none_or(|time| time <= std::time::Instant::now())
            && let Some(url) = url.filter(|url| valid_artwork_url(url))
        {
            let url = url.to_owned();
            let (send, receive) = std::sync::mpsc::channel();
            self.pending = Some(receive);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = send.send(fetch_artwork(&url, blur, size));
                ctx.request_repaint();
            });
        }
        self.texture.as_ref()
    }
}

#[derive(Default)]
pub struct ArtworkCache {
    entries: std::collections::HashMap<String, (Artwork, u64)>,
    access: u64,
}

impl ArtworkCache {
    pub fn poll(&mut self, ctx: &egui::Context) {
        for (artwork, _) in self.entries.values_mut() {
            artwork.poll(ctx);
        }
    }

    pub fn thumbnail(
        &mut self,
        ui: &Ui,
        rect: egui::Rect,
        url: Option<&str>,
    ) -> Option<&egui::TextureHandle> {
        let url = url.filter(|url| ui.is_rect_visible(rect) && valid_artwork_url(url))?;
        self.access += 1;
        let capacity = self
            .entries
            .values()
            .filter(|(art, _)| art.is_loading())
            .count()
            < 6;
        if !self.entries.contains_key(url) {
            if !capacity {
                return None;
            }
            if self.entries.len() >= 72 {
                let oldest = self
                    .entries
                    .iter()
                    .filter(|(_, (art, _))| !art.is_loading())
                    .min_by_key(|(_, (_, access))| access)
                    .map(|(url, _)| url.clone())?;
                self.entries.remove(&oldest);
            }
            self.entries
                .insert(url.to_owned(), (Artwork::default(), self.access));
        }
        let (art, last_access) = self.entries.get_mut(url)?;
        *last_access = self.access;
        if capacity {
            art.update_inner(ui.ctx(), Some(url), false, 160)
        } else {
            art.texture_for(Some(url))
        }
    }

    pub fn colors_for(&self, url: Option<&str>) -> Option<AlbumColors> {
        self.entries
            .get(url?)
            .and_then(|(art, _)| art.colors_for(url))
    }
}

struct DecodedArtwork {
    image: egui::ColorImage,
    colors: AlbumColors,
    blurred: Option<egui::ColorImage>,
}

#[derive(Clone, Copy)]
pub struct AlbumColors {
    seeds: [u32; 5],
    count: usize,
    pub colorfulness: f32,
}

impl AlbumColors {
    pub fn seeds(&self) -> &[u32] {
        &self.seeds[..self.count]
    }
}

fn album_colors(image: &image::DynamicImage) -> AlbumColors {
    #[derive(Clone, Copy, Default)]
    struct Bucket {
        sum: [f32; 3],
        weight: f32,
    }

    let pixels = image
        .resize_exact(32, 32, image::imageops::FilterType::Nearest)
        .to_rgba8();
    let mut buckets = [Bucket::default(); 12];
    let mut neutral = Bucket::default();
    let mut differences = [0.0_f32; 2];
    let mut squares = [0.0_f32; 2];
    let mut opaque = 0.0_f32;

    for pixel in pixels.pixels() {
        let [r, g, b, a] = pixel.0;
        if a < 128 {
            continue;
        }
        let [red, green, blue] = [r, g, b].map(f32::from);
        let axes = [(red - green).abs(), ((red + green) * 0.5 - blue).abs()];
        for i in 0..2 {
            differences[i] += axes[i];
            squares[i] += axes[i] * axes[i];
        }
        opaque += 1.0;
        let max = red.max(green).max(blue);
        let min = red.min(green).min(blue);
        if max < 32.0 || min > 235.0 {
            continue;
        }
        let saturation = (max - min) / max;
        let (bucket, weight) = if saturation >= 0.20 {
            let argb = u32::from_be_bytes([255, r, g, b]);
            let hue = mcu_hct::Hct::from_int(argb).hue();
            (
                &mut buckets[((hue / 30.0).round() as usize) % 12],
                0.25 + saturation,
            )
        } else {
            (&mut neutral, 1.0)
        };
        for (sum, channel) in bucket.sum.iter_mut().zip([red, green, blue]) {
            *sum += channel * weight;
        }
        bucket.weight += weight;
    }

    buckets.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    let mut result = AlbumColors {
        seeds: [0; 5],
        count: 0,
        colorfulness: 0.0,
    };
    if opaque > 0.0 {
        let mean = differences.map(|sum| sum / opaque);
        let variance =
            squares[0] / opaque - mean[0].powi(2) + squares[1] / opaque - mean[1].powi(2);
        result.colorfulness = variance.max(0.0).sqrt() + 0.3 * mean[0].hypot(mean[1]);
    }
    for bucket in buckets
        .into_iter()
        .chain([neutral])
        .filter(|bucket| bucket.weight > 0.0)
        .take(result.seeds.len())
    {
        let [r, g, b] = bucket
            .sum
            .map(|value| (value / bucket.weight).round() as u8);
        result.seeds[result.count] = u32::from_be_bytes([0, r, g, b]);
        result.count += 1;
    }
    result
}

fn fetch_artwork(url: &str, blur: bool, size: u32) -> Option<DecodedArtwork> {
    use std::io::Read;
    use std::time::Duration;
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(5))
        .build();
    let response = agent
        .get(url)
        .set("User-Agent", "Mozilla/5.0")
        .set("Accept", "image/webp,image/png,image/jpeg")
        .call()
        .ok()?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(2 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    decode_artwork(bytes, blur, size)
}

fn decode_artwork(bytes: Vec<u8>, blur: bool, size: u32) -> Option<DecodedArtwork> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(24 * 1024 * 1024);
    reader.limits(limits);
    let original = reader.decode().ok()?;
    let colors = album_colors(&original);
    let decode = |rgba: image::RgbaImage| {
        egui::ColorImage::from_rgba_unmultiplied(
            [rgba.width() as usize, rgba.height() as usize],
            rgba.as_raw(),
        )
    };
    Some(DecodedArtwork {
        colors,
        image: decode(original.thumbnail(size, size).to_rgba8()),
        blurred: blur.then(|| decode(original.thumbnail(64, 64).blur(4.0).to_rgba8())),
    })
}

pub fn playlist_row(
    ui: &mut Ui,
    icon_name: &str,
    title: &str,
    detail: &str,
    selected: bool,
) -> bool {
    playlist_row_with_cover(ui, icon_name, title, detail, selected, None)
}

pub fn playlist_row_with_cover(
    ui: &mut Ui,
    icon_name: &str,
    title: &str,
    detail: &str,
    selected: bool,
    image: Option<&egui::TextureHandle>,
) -> bool {
    let p = theme::palette(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 60.0), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, title)
    });
    if selected || response.hovered() {
        ui.painter()
            .rect_filled(rect, 8, if selected { p.selected } else { p.high });
    }
    let badge = egui::Rect::from_center_size(
        rect.left_center() + Vec2::new(33.0, 0.0),
        egui::vec2(48.0, 44.0),
    );
    ui.painter().rect(
        badge,
        8,
        if icon_name == "♥" {
            p.selected
        } else {
            p.high
        },
        Stroke::new(1.0_f32, p.outline_variant.gamma_multiply(0.4)),
        egui::StrokeKind::Inside,
    );
    if let Some(image) = image {
        rounded_artwork(ui, badge, image, 8);
    } else {
        icon(ui.painter(), badge.center(), icon_name, p.primary);
    }
    let align = egui::Align2::LEFT_CENTER;
    let label = ui.painter().with_clip_rect(egui::Rect::from_min_max(
        rect.min + egui::vec2(70.0, 0.0),
        rect.max - egui::vec2(7.0, 0.0),
    ));
    label.text(
        rect.left_center() + egui::vec2(70.0, -8.0),
        align,
        title,
        FontId::new(14.0, bold_family()),
        p.text,
    );
    label.text(
        rect.left_center() + egui::vec2(70.0, 11.0),
        align,
        detail,
        FontId::proportional(12.0),
        p.muted,
    );
    response.on_hover_text(title).clicked()
}

pub fn settings_slider(
    ui: &mut Ui,
    title: &str,
    value: &mut f64,
    min: f64,
    max: f64,
    unit: &str,
) -> bool {
    let p = theme::palette(ui.ctx());
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(16.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(format!("{value:.0}{unit}")).color(p.muted));
        });
    });
    ui.add_space(8.0);
    let mut relative = *value - min;
    if transport_slider(
        ui,
        title,
        &mut relative,
        max - min,
        ui.available_width(),
        false,
    ) {
        *value = (min + relative).round();
        return true;
    }
    false
}

pub fn color_swatch(ui: &mut Ui, label: &str, seed: u32, selected: bool) -> bool {
    let p = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(31.0), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label)
    });
    let center = rect.center();
    let fill = theme::rgb(seed);
    ui.painter().circle_filled(center, 12.5, fill);
    if selected || response.hovered() || response.has_focus() {
        ui.painter()
            .circle_stroke(center, 14.5, Stroke::new(1.5_f32, p.text));
    }
    if selected {
        let ink = if fill.r() as u32 * 2126 + fill.g() as u32 * 7152 + fill.b() as u32 * 722
            > 1_500_000
        {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
        ui.painter().add(egui::Shape::line(
            vec![
                center + egui::vec2(-5.0, 0.0),
                center + egui::vec2(-1.5, 3.5),
                center + egui::vec2(5.5, -4.0),
            ],
            Stroke::new(2.0_f32, ink),
        ));
    }
    response.on_hover_text(label).clicked()
}

pub fn settings_chip(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let p = theme::palette(ui.ctx());
    let text = if selected {
        format!("✓  {label}")
    } else {
        label.to_owned()
    };
    ui.add(
        egui::Button::new(RichText::new(text).color(if selected { p.primary } else { p.text }))
            .selected(selected)
            .fill(if selected { p.selected } else { p.low })
            .stroke(Stroke::new(
                1.0_f32,
                if selected {
                    p.primary
                } else {
                    p.outline_variant
                },
            ))
            .corner_radius(12)
            .min_size(egui::vec2(84.0, 34.0)),
    )
    .clicked()
}

pub fn settings_card(ui: &mut Ui, index: usize, total: usize, render: impl FnOnce(&mut Ui)) {
    let p = theme::palette(ui.ctx());
    let (top, bottom) = (
        if index == 0 { 24 } else { 6 },
        if index + 1 == total { 24 } else { 6 },
    );
    Frame::new()
        .fill(p.high.gamma_multiply(0.5))
        .corner_radius(egui::CornerRadius {
            nw: top,
            ne: top,
            sw: bottom,
            se: bottom,
        })
        .inner_margin(Margin::symmetric(20, 14))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            render(ui);
        });
}

pub fn settings_row(
    ui: &mut Ui,
    symbol: &str,
    title: &str,
    description: &str,
    trailing: impl FnOnce(&mut Ui),
) {
    let p = theme::palette(ui.ctx());
    ui.horizontal(|ui| {
        let (badge, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
        ui.painter()
            .rect_filled(badge, 12, p.primary.gamma_multiply(0.10));
        icon(ui.painter(), badge.center(), symbol, p.primary);
        ui.add_space(8.0);
        let width = (ui.available_width() - 64.0).max(60.0);
        ui.allocate_ui_with_layout(
            egui::vec2(width, 40.0),
            Layout::top_down(Align::LEFT),
            |ui| {
                ui.set_width(width);
                ui.label(RichText::new(title).size(16.0));
                if !description.is_empty() {
                    ui.label(RichText::new(description).color(p.muted));
                }
            },
        );
        trailing(ui);
    });
}

pub fn switch(ui: &mut Ui, label: &str, checked: &mut bool) {
    let p = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::new(52.0, 32.0), Sense::click());
    if response.clicked() {
        *checked = !*checked;
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *checked, label)
    });
    let t = motion(ui.ctx(), response.id.with("switch"), *checked, 0.18);
    let blend = |a: Color32, b: Color32| a.lerp_to_gamma(b, t);
    ui.painter().rect(
        rect,
        16,
        blend(p.highest, p.primary),
        Stroke::new(2.0_f32, p.outline.gamma_multiply(1.0 - t)),
        egui::StrokeKind::Inside,
    );
    let center = egui::pos2(
        egui::lerp((rect.left() + 16.0)..=(rect.right() - 16.0), t),
        rect.center().y,
    );
    ui.painter().circle_filled(
        center,
        egui::lerp(8.0..=12.0, t),
        blend(p.outline, p.on_primary),
    );
}

#[cfg(test)]
mod tests {
    use super::album_colors;
    use image::{DynamicImage, Rgba, RgbaImage};

    #[test]
    fn sliding_library_keeps_content_size_and_reserves_only_visible_width() {
        use super::*;
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 600.0));
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                egui::SidePanel::left("animated-test")
                    .exact_width(100.0)
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        let mut child = motion_panel(
                            ui,
                            egui::vec2(200.0, 600.0),
                            egui::Align2::RIGHT_TOP,
                            Vec2::ZERO,
                            0.5,
                        );
                        assert_eq!(child.max_rect().width(), 200.0);
                        assert_eq!(child.clip_rect().width(), 100.0);
                        child.label("Library");
                    });
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        assert_eq!(ui.max_rect().left(), 100.0);
                    });
            },
        );
    }

    #[test]
    fn album_palette_uses_populated_hues_and_detects_neutral_art() {
        let mut image = RgbaImage::from_pixel(32, 32, Rgba([24, 145, 235, 255]));
        for x in 0..12 {
            for y in 0..32 {
                image.put_pixel(x, y, Rgba([225, 18, 65, 255]));
            }
        }
        let colors = album_colors(&DynamicImage::ImageRgba8(image));
        assert_eq!(colors.seeds(), [0x1891EB, 0xE11241]);
        assert!(colors.colorfulness > 40.0);
        let neutral = RgbaImage::from_pixel(32, 32, Rgba([100, 100, 100, 255]));
        let colors = album_colors(&DynamicImage::ImageRgba8(neutral));
        assert_eq!(colors.seeds(), [0x646464]);
        assert_eq!(colors.colorfulness, 0.0);
    }
    #[test]
    fn png_and_webp_covers_render_and_supply_a_theme_seed() {
        for format in [image::ImageFormat::Png, image::ImageFormat::WebP] {
            let pixels = image::RgbaImage::from_pixel(10, 10, image::Rgba([24, 145, 235, 255]));
            let mut data = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(pixels)
                .write_to(&mut data, format)
                .unwrap();
            let artwork = super::decode_artwork(data.into_inner(), true, 160).unwrap();
            assert_eq!(artwork.colors.seeds(), [0x1891EB]);
            assert!(artwork.blurred.is_some());
        }
    }
}
