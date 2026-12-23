use crate::{Desktop, Page, PlaylistEditor, Track, studio, theme};
use eframe::egui::{self, Ui};

#[derive(Default)]
pub struct Browser {
    tab: Tab,
    selected: Option<(String, String)>,
    filter: String,
    alphabetical: bool,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Tab {
    #[default]
    All,
    Tracks,
    Playlists,
    Artists,
    Albums,
}

fn group(track: &Track, tab: Tab) -> Option<(String, String)> {
    let artist = track.artist.trim();
    let artist = if crate::catalog::parse_duration(artist).is_some() {
        ""
    } else {
        artist
    };
    match tab {
        Tab::Artists if !artist.is_empty() => Some((artist.to_owned(), String::new())),
        Tab::Albums => Some((track.album.as_deref()?.trim().to_owned(), artist.to_owned())),
        _ => None,
    }
    .filter(|(name, _)| !name.is_empty())
}

const SIDEBAR_NAV_HEIGHT: f32 = 52.0;
const SIDEBAR_PLAYLIST_HEIGHT: f32 = 64.0;

#[derive(Clone)]
enum SidebarEntry {
    Liked,
    Local(usize, String),
    Downloads,
    Cached,
}

impl SidebarEntry {
    fn key(&self) -> &str {
        match self {
            Self::Liked => "builtin:liked",
            Self::Local(_, key) => key,
            Self::Downloads => "builtin:downloads",
            Self::Cached => "builtin:cached",
        }
    }
}

#[derive(Clone)]
struct RailDrag {
    key: String,
    start_y: f32,
    delta: f32,
}

fn sidebar_order(entries: Vec<SidebarEntry>, saved: &[String]) -> Vec<SidebarEntry> {
    let mut ordered = Vec::new();
    for key in saved {
        if !ordered.iter().any(|item: &SidebarEntry| item.key() == key)
            && let Some(item) = entries.iter().find(|item| item.key() == key)
        {
            ordered.push(item.clone());
        }
    }
    for item in entries {
        if ordered.iter().any(|existing| existing.key() == item.key()) {
            continue;
        }
        let index = match item {
            SidebarEntry::Liked => 0,
            SidebarEntry::Local(..) => ordered
                .iter()
                .position(|item| matches!(item, SidebarEntry::Downloads | SidebarEntry::Cached))
                .unwrap_or(ordered.len()),
            SidebarEntry::Downloads | SidebarEntry::Cached => ordered.len(),
        };
        ordered.insert(index, item);
    }
    ordered
}

fn drag_destination(from: usize, delta: f32, rows: usize) -> usize {
    (from as f32 + delta / SIDEBAR_PLAYLIST_HEIGHT)
        .round()
        .clamp(0.0, rows.saturating_sub(1) as f32) as usize
}

#[derive(Clone, Copy)]
enum SidebarGlyph<'a> {
    Material(&'a str),
    Custom(&'a str),
}

fn sidebar_icon(
    painter: &egui::Painter,
    center: egui::Pos2,
    icon: SidebarGlyph<'_>,
    size: f32,
    color: egui::Color32,
) {
    match icon {
        SidebarGlyph::Material(name) => {
            if !studio::material_icon(painter, center, name, size, color) {
                let fallback = match name {
                    "Home" => "⌂",
                    "Search" => "⌕",
                    "LibraryMusic" => "books",
                    "Headphones" => "together",
                    "Favorite" => "♥",
                    "Download" => "↓",
                    "CloudDownload" => "↓",
                    "Cached" => "↻",
                    "Settings" => "⚙",
                    "Menu" => "≡",
                    "Add" => "+",
                    "MoreHoriz" => "•••",
                    "DragHandle" => "≡",
                    "QueueMusic" => "queue",
                    _ => "note",
                };
                studio::icon(painter, center, fallback, color);
            }
        }
        SidebarGlyph::Custom(name) => studio::icon(painter, center, name, color),
    }
}

fn sidebar_cover_gradient(
    painter: &egui::Painter,
    rect: egui::Rect,
    top: egui::Color32,
    bottom: egui::Color32,
) {
    let radius = 8.0;
    let mut mesh = egui::epaint::Mesh::default();
    mesh.colored_vertex(rect.center(), top.lerp_to_gamma(bottom, 0.5));
    for (corner, start) in [
        (rect.right_top() + egui::vec2(-radius, radius), -0.5),
        (rect.right_bottom() - egui::vec2(radius, radius), 0.0),
        (rect.left_bottom() + egui::vec2(radius, -radius), 0.5),
        (rect.left_top() + egui::vec2(radius, radius), 1.0),
    ] {
        for step in 0..=10 {
            let angle = (start + 0.05 * step as f32) * std::f32::consts::PI;
            let point = corner + egui::vec2(angle.cos(), angle.sin()) * radius;
            let t = ((point.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
            mesh.colored_vertex(point, top.lerp_to_gamma(bottom, t));
        }
    }
    let last = mesh.vertices.len() as u32 - 1;
    for index in 1..last {
        mesh.add_triangle(0, index, index + 1);
    }
    mesh.add_triangle(0, last, 1);
    painter.add(egui::Shape::mesh(mesh));
}

fn sidebar_label(ui: &Ui, rect: egui::Rect, label: &str, font: egui::FontId, color: egui::Color32) {
    if rect.width() <= 0.0 {
        return;
    }
    let mut job = egui::text::LayoutJob::single_section(
        label.to_owned(),
        egui::TextFormat::simple(font, color),
    );
    job.wrap.max_width = rect.width();
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(job);
    let anchor = egui::Align2::LEFT_CENTER.align_size_within_rect(galley.size(), rect);
    ui.painter()
        .with_clip_rect(rect)
        .galley(anchor.min, galley, color);
}

fn x_inset(rect: egui::Rect, left: f32, right: f32) -> egui::Rect {
    egui::Rect::from_min_max(
        rect.min + egui::vec2(left, 0.0),
        egui::pos2(
            (rect.right() - right).max(rect.left() + left),
            rect.bottom(),
        ),
    )
}

fn sidebar_rule(ui: &mut Ui) {
    let (row, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    let line = x_inset(row, 16.0, 16.0);
    ui.painter().hline(
        line.x_range(),
        line.center().y,
        egui::Stroke::new(
            1.0_f32,
            theme::palette(ui.ctx())
                .outline_variant
                .gamma_multiply(0.30),
        ),
    );
}

fn sidebar_menu_button(
    ui: &Ui,
    rect: egui::Rect,
    icon: SidebarGlyph<'_>,
    label: &str,
) -> egui::Response {
    let response = ui.interact(rect, ui.id().with(label), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let p = theme::palette(ui.ctx());
    let hover = studio::motion(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered() || response.has_focus(),
        0.15,
    );
    if hover > 0.0 {
        ui.painter()
            .rect_filled(rect, 18, p.high.gamma_multiply(hover));
    }
    let size = if label == "Collapse library" {
        19.0
    } else {
        18.0
    };
    sidebar_icon(ui.painter(), rect.center(), icon, size, p.muted);
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label)
}

fn sidebar_nav(ui: &mut Ui, icon: SidebarGlyph<'_>, label: &str, selected: bool) -> bool {
    let (id, row) = ui.allocate_space(egui::vec2(ui.available_width(), SIDEBAR_NAV_HEIGHT));
    let rect = x_inset(row, 10.0, 10.0).shrink2(egui::vec2(0.0, 6.0));
    let response = ui.interact(rect, id, egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label)
    });
    let p = theme::palette(ui.ctx());
    let hover = studio::motion(
        ui.ctx(),
        id.with("hover"),
        response.hovered() || response.has_focus(),
        0.20,
    );
    let active = studio::motion(ui.ctx(), id.with("selected"), selected, 0.20);
    let fill = p
        .low
        .lerp_to_gamma(p.high, hover)
        .lerp_to_gamma(p.selected, active);
    ui.painter().rect_filled(rect, 9, fill);
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            9,
            egui::Stroke::new(1.0_f32, p.primary),
            egui::StrokeKind::Inside,
        );
    }
    sidebar_icon(
        ui.painter(),
        rect.left_center() + egui::vec2(26.0, 0.0),
        icon,
        20.0,
        if selected { p.on_selected } else { p.muted },
    );
    let font = if selected {
        egui::FontId::new(14.0, studio::bold_family())
    } else {
        egui::FontId::proportional(14.0)
    };
    sidebar_label(
        ui,
        x_inset(rect, 50.0, 16.0),
        label,
        font,
        if selected { p.on_selected } else { p.text },
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

enum PlaylistArt<'a> {
    Builtin {
        icon: SidebarGlyph<'a>,
        accent: egui::Color32,
        container: egui::Color32,
        top_alpha: f32,
        bottom_alpha: f32,
        border_alpha: f32,
    },
    Placeholder(&'a str),
    Cover(&'a egui::TextureHandle),
    Collage([Option<egui::TextureHandle>; 4], bool),
}

fn playlist_sidebar_look(
    ui: &Ui,
    rect: egui::Rect,
    response: &egui::Response,
    art: PlaylistArt<'_>,
    name: &str,
    subtitle: &str,
    selected: bool,
    dragging: bool,
    has_handle: bool,
    cache_count: Option<usize>,
) {
    let p = theme::palette(ui.ctx());
    let hover = studio::motion(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered() || response.has_focus(),
        0.18,
    );
    let active = studio::motion(
        ui.ctx(),
        response.id.with("selected"),
        selected || dragging,
        0.18,
    );
    let painter = ui.painter();
    if dragging {
        painter.rect_filled(
            rect.translate(egui::vec2(0.0, 3.0)).expand(2.0),
            10,
            p.background,
        );
    }
    painter.rect_filled(
        rect,
        10,
        p.low
            .lerp_to_gamma(p.highest, hover * 0.70)
            .lerp_to_gamma(p.selected, active * 0.55),
    );
    let badge = egui::Rect::from_center_size(
        rect.left_center() + egui::vec2(34.0, 0.0),
        egui::vec2(48.0, if has_handle { 44.0 } else { 48.0 }),
    );
    match art {
        PlaylistArt::Cover(texture) => studio::rounded_artwork(ui, badge, texture, 8),
        PlaylistArt::Collage(tiles, grid) => {
            sidebar_cover_gradient(painter, badge, p.high, p.highest);
            sidebar_icon(
                painter,
                badge.center(),
                SidebarGlyph::Material("QueueMusic"),
                22.0,
                p.primary.gamma_multiply(0.75),
            );
            for (index, texture) in tiles.iter().enumerate() {
                if let Some(texture) = texture {
                    let (rect, radius) = collage_tile(badge, index, grid);
                    studio::rounded_artwork(ui, rect, texture, radius);
                }
            }
        }
        PlaylistArt::Placeholder(glyph) => {
            painter.rect_filled(badge, 8, p.high);
            sidebar_icon(
                painter,
                badge.center(),
                if glyph == "queue" {
                    SidebarGlyph::Material("QueueMusic")
                } else {
                    SidebarGlyph::Custom(glyph)
                },
                22.0,
                p.muted.gamma_multiply(0.50),
            );
        }
        PlaylistArt::Builtin {
            icon,
            accent,
            container,
            top_alpha,
            bottom_alpha,
            border_alpha,
        } => {
            let base = p
                .low
                .lerp_to_gamma(p.highest, hover * 0.70)
                .lerp_to_gamma(p.selected, active * 0.55);
            sidebar_cover_gradient(
                painter,
                badge,
                base.lerp_to_gamma(accent, top_alpha),
                base.lerp_to_gamma(container, bottom_alpha),
            );
            painter.rect_stroke(
                badge,
                8,
                egui::Stroke::new(1.0_f32, base.lerp_to_gamma(accent, border_alpha)),
                egui::StrokeKind::Inside,
            );
            sidebar_icon(painter, badge.center(), icon, 22.0, accent);
        }
    }

    let mut right = if has_handle { 42.0 } else { 10.0 };
    if let Some(count) = cache_count.filter(|&count| count > 0) {
        let galley =
            painter.layout_no_wrap(count.to_string(), egui::FontId::proportional(11.0), p.muted);
        let size = galley.size() + egui::vec2(12.0, 4.0);
        let chip = egui::Rect::from_center_size(
            rect.right_center() - egui::vec2(right + 4.0 + size.x / 2.0, 0.0),
            size,
        );
        painter.rect_filled(chip, 10, p.high);
        painter.galley(chip.center() - galley.size() / 2.0, galley, p.muted);
        right += size.x + 4.0;
    }

    let text = x_inset(rect, 70.0, right);
    let title = egui::Rect::from_min_max(text.min, egui::pos2(text.right(), text.center().y));
    let sub = egui::Rect::from_min_max(egui::pos2(text.left(), text.center().y), text.max);
    sidebar_label(
        ui,
        title.translate(egui::vec2(0.0, 6.0)),
        name,
        egui::FontId::new(14.0, studio::bold_family()),
        if selected { p.primary } else { p.text },
    );
    sidebar_label(
        ui,
        sub.translate(egui::vec2(0.0, -5.0)),
        subtitle,
        egui::FontId::proportional(12.0),
        p.muted,
    );
    if has_handle {
        let center = rect.right_center() - egui::vec2(26.0, 0.0);
        let tint = if dragging {
            p.primary
        } else {
            p.muted.gamma_multiply(0.25 + hover * 0.75)
        };
        sidebar_icon(
            painter,
            center,
            SidebarGlyph::Material("DragHandle"),
            16.0,
            tint,
        );
    }
}

fn collage_covers(tracks: &[Track]) -> Vec<std::borrow::Cow<'_, str>> {
    let mut first = Vec::new();
    let mut distinct = Vec::new();
    for cover in tracks
        .iter()
        .filter_map(Track::cover_url)
        .filter(|cover| !cover.trim().is_empty())
    {
        if first.len() < 4 {
            first.push(cover.clone());
        }
        if !distinct.contains(&cover) {
            distinct.push(cover);
            if distinct.len() == 4 {
                return distinct;
            }
        }
    }
    if first.len() == 4 && distinct.len() >= 2 {
        first
    } else {
        distinct.truncate(1);
        distinct
    }
}

fn collage_tile(badge: egui::Rect, index: usize, grid: bool) -> (egui::Rect, egui::CornerRadius) {
    let corner = |matches| if matches { 8 } else { 0 };
    if grid {
        let tile = badge.size() / 2.0;
        let offset = egui::vec2((index % 2) as f32 * tile.x, (index / 2) as f32 * tile.y);
        (
            egui::Rect::from_min_size(badge.min + offset, tile),
            egui::CornerRadius {
                nw: corner(index == 0),
                ne: corner(index == 1),
                sw: corner(index == 2),
                se: corner(index == 3),
            },
        )
    } else {
        (badge, egui::CornerRadius::same(8))
    }
}

fn track_count(count: usize) -> String {
    format!(
        "Playlist • {count} song{}",
        if count == 1 { "" } else { "s" }
    )
}

fn sidebar_note(ui: &mut Ui, note: &str, color: egui::Color32) {
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        ui.allocate_ui_with_layout(
            egui::vec2((ui.available_width() - 20.0).max(0.0), 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.add_space(2.0);
                ui.add(egui::Label::new(egui::RichText::new(note).size(13.0).color(color)).wrap());
                ui.add_space(8.0);
            },
        );
    });
}

#[cfg(test)]
mod sidebar_tests {
    use super::*;

    fn keys(items: &[SidebarEntry]) -> Vec<&str> {
        items.iter().map(SidebarEntry::key).collect()
    }

    fn entries() -> Vec<SidebarEntry> {
        vec![
            SidebarEntry::Liked,
            SidebarEntry::Local(0, "local:a".into()),
            SidebarEntry::Local(1, "local:b".into()),
            SidebarEntry::Downloads,
            SidebarEntry::Cached,
        ]
    }

    #[test]
    fn sidebar_default_order_and_new_entries_preserve_manual_positions() {
        assert_eq!(
            keys(&sidebar_order(entries(), &[])),
            [
                "builtin:liked",
                "local:a",
                "local:b",
                "builtin:downloads",
                "builtin:cached"
            ]
        );
        let saved = [
            "local:b",
            "local:b",
            "missing",
            "builtin:cached",
            "builtin:downloads",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
        assert_eq!(
            keys(&sidebar_order(entries(), &saved)),
            [
                "builtin:liked",
                "local:b",
                "local:a",
                "builtin:cached",
                "builtin:downloads"
            ]
        );
    }

    #[test]
    fn drag_order_changes_after_half_a_row_and_stays_in_bounds() {
        assert_eq!(drag_destination(2, 31.0, 5), 2);
        assert_eq!(drag_destination(2, 32.0, 5), 3);
        assert_eq!(drag_destination(2, -500.0, 5), 0);
        assert_eq!(drag_destination(2, 500.0, 5), 4);
    }
}

const RAIL_BUTTON_SIZE: f32 = 42.0;

fn rail_button(ui: &mut Ui, icon: SidebarGlyph<'_>, label: &str, selected: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::Vec2::splat(RAIL_BUTTON_SIZE), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label)
    });

    let palette = theme::palette(ui.ctx());
    let hover = studio::motion(
        ui.ctx(),
        response.id.with("rail-hover"),
        response.hovered() || response.has_focus(),
        0.16,
    );
    let active = studio::motion(ui.ctx(), response.id.with("rail-active"), selected, 0.16);
    let base = palette.low.lerp_to_gamma(palette.selected, active);
    let content = palette.muted.lerp_to_gamma(palette.on_selected, active);
    let fill = base.lerp_to_gamma(content, 0.08 * hover);
    ui.painter().rect_filled(rect, 8, fill);
    sidebar_icon(ui.painter(), rect.center(), icon, 20.0, content);

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label)
}

impl Desktop {
    pub fn navigation_rail(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let viewport_height = ui.available_height();
        let width = ui.available_width();
        let library_selected = matches!(
            self.page,
            Page::Library
                | Page::LocalPlaylist(_)
                | Page::Local
                | Page::Playlist { .. }
                | Page::Liked
                | Page::Downloads
                | Page::Cached
        );
        egui::ScrollArea::vertical()
            .id_salt("original-destinations")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_min_width(width);
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.vertical_centered(|ui| {
                    let start = ui.next_widget_position().y;
                    if rail_button(
                        ui,
                        SidebarGlyph::Material("Menu"),
                        "Expand library sidebar",
                        false,
                    )
                    .clicked()
                    {
                        self.preferences.collapsed_library = false;
                    }
                    ui.add_space(17.0);
                    for (name, normal, active, page, selected) in [
                        (
                            "Home",
                            "HomeOutlined",
                            "Home",
                            Page::Home,
                            self.page == Page::Home,
                        ),
                        (
                            "Library",
                            "LibraryMusicOutlined",
                            "LibraryMusic",
                            Page::Library,
                            library_selected,
                        ),
                        (
                            "History",
                            "HistoryOutlined",
                            "History",
                            Page::History,
                            self.page == Page::History,
                        ),
                        (
                            "Statistics",
                            "StatisticsOutlined",
                            "Statistics",
                            Page::Statistics,
                            self.page == Page::Statistics,
                        ),
                        (
                            "Together",
                            "TogetherOutlined",
                            "Together",
                            Page::Together,
                            self.page == Page::Together,
                        ),
                    ] {
                        let p = theme::palette(&ctx);
                        let (rect, response) = ui.allocate_exact_size(
                            egui::vec2(width.min(92.0), 64.0),
                            egui::Sense::click(),
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::Button,
                                true,
                                selected,
                                name,
                            )
                        });
                        let t = studio::motion(&ctx, response.id.with("indicator"), selected, 0.20);
                        let hover = studio::motion(
                            &ctx,
                            response.id.with("hover"),
                            response.hovered() || response.has_focus(),
                            0.16,
                        );
                        let indicator = egui::Rect::from_center_size(
                            rect.center_top() + egui::vec2(0.0, 22.0),
                            egui::vec2(56.0, 32.0),
                        );
                        ui.painter()
                            .rect_filled(indicator, 16, p.selected.gamma_multiply(t));
                        ui.painter().rect_filled(
                            indicator,
                            16,
                            p.highest.gamma_multiply(hover * 0.35 * (1.0 - t)),
                        );
                        studio::material_icon(
                            ui.painter(),
                            indicator.center(),
                            if selected { active } else { normal },
                            24.0,
                            p.muted.lerp_to_gamma(p.on_selected, t),
                        );
                        ui.painter().text(
                            egui::pos2(rect.center().x, rect.bottom() - 10.0),
                            egui::Align2::CENTER_CENTER,
                            name,
                            egui::FontId::proportional(12.0),
                            if selected { p.text } else { p.muted },
                        );
                        if response
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.navigate(&ctx, page);
                        }
                    }
                    let consumed = ui.next_widget_position().y - start;
                    ui.add_space((viewport_height - consumed - 94.0).max(0.0));
                    if rail_button(
                        ui,
                        SidebarGlyph::Material("SettingsOutlined"),
                        "Settings",
                        self.page == Page::Settings,
                    )
                    .clicked()
                    {
                        self.navigate(&ctx, Page::Settings);
                    }
                    let more = rail_button(
                        ui,
                        SidebarGlyph::Material("MoreHoriz"),
                        "More destinations",
                        self.queue_open,
                    );
                    self.sidebar_more(ui, &more);
                });
            });
    }

    fn sidebar_search(&mut self, ctx: &egui::Context) {
        if !matches!(self.page, Page::Search(_)) || self.lyrics_activity.is_some() {
            self.navigate(ctx, Page::Search(self.query.trim().to_owned()));
        }
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("global-search")));
    }

    fn sidebar_more(&mut self, ui: &mut Ui, response: &egui::Response) {
        let ctx = ui.ctx().clone();
        egui::Popup::menu(response).show(|ui| {
            let library_selected = matches!(
                self.page,
                Page::Library | Page::Local | Page::LocalPlaylist(_) | Page::Playlist { .. }
            );
            for (label, page, selected) in [
                ("Library", Page::Library, library_selected),
                ("History", Page::History, self.page == Page::History),
                (
                    "Statistics",
                    Page::Statistics,
                    self.page == Page::Statistics,
                ),
            ] {
                if ui.selectable_label(selected, label).clicked() {
                    self.navigate(&ctx, page);
                    ui.close();
                }
            }
            if ui.selectable_label(self.queue_open, "Queue").clicked() {
                self.queue_open = !self.queue_open;
                ui.close();
            }
        });
    }

    pub fn expanded_library(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let p = theme::palette(&ctx);
        let height = ui.available_height();
        ui.spacing_mut().item_spacing.y = 0.0;

        if height < 320.0 {
            // At minimum window height give every destination a scroll route.
            egui::ScrollArea::vertical()
                .id_salt("short-library-sidebar")
                .auto_shrink([false, false])
                .show(ui, |ui| self.expanded_sidebar_contents(ui, None, p));
        } else {
            self.expanded_sidebar_contents(ui, Some(height), p);
        }
    }

    fn expanded_sidebar_contents(&mut self, ui: &mut Ui, height: Option<f32>, p: theme::Palette) {
        let ctx = ui.ctx().clone();
        let (header, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 49.0), egui::Sense::hover());
        let header = header.translate(egui::vec2(0.0, 1.5));
        let collapse = egui::Rect::from_center_size(
            header.right_center() - egui::vec2(25.0, 0.0),
            egui::Vec2::splat(36.0),
        );
        let more = collapse.translate(egui::vec2(-36.0, 0.0));
        sidebar_label(
            ui,
            x_inset(header, 17.0, 83.0),
            "Library",
            egui::FontId::new(20.0, studio::bold_family()),
            p.text,
        );
        if sidebar_menu_button(
            ui,
            collapse,
            SidebarGlyph::Material("Menu"),
            "Collapse library",
        )
        .clicked()
        {
            self.preferences.collapsed_library = true;
        }
        let more = sidebar_menu_button(
            ui,
            more,
            SidebarGlyph::Material("MoreHoriz"),
            "More destinations",
        );
        self.sidebar_more(ui, &more);

        if sidebar_nav(
            ui,
            SidebarGlyph::Material("Home"),
            "Home",
            self.page == Page::Home,
        ) {
            self.navigate(&ctx, Page::Home);
        }
        if sidebar_nav(
            ui,
            SidebarGlyph::Material("Search"),
            "Search",
            matches!(self.page, Page::Search(_)),
        ) {
            self.sidebar_search(&ctx);
        }
        ui.add_space(8.0);
        sidebar_rule(ui);
        ui.add_space(6.0);
        let (header, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 38.0), egui::Sense::hover());
        sidebar_label(
            ui,
            x_inset(header, 20.0, 40.0),
            "PLAYLISTS",
            egui::FontId::new(11.0, studio::bold_family()),
            p.primary.gamma_multiply(0.85),
        );
        let add = egui::Rect::from_center_size(
            header.right_center() - egui::vec2(26.0, 0.0),
            egui::Vec2::splat(28.0),
        );
        if sidebar_menu_button(ui, add, SidebarGlyph::Material("Add"), "Create playlist").clicked()
        {
            self.playlist_editor = Some(PlaylistEditor {
                request_focus: true,
                ..Default::default()
            });
        }

        if height.is_some() {
            let footer_height = 1.0 + 2.0 * SIDEBAR_NAV_HEIGHT + 8.0;
            egui::ScrollArea::vertical()
                .id_salt("library-playlists")
                .min_scrolled_height(0.0)
                .max_height((ui.available_height() - footer_height).max(10.0))
                .auto_shrink([false, false])
                .show(ui, |ui| self.sidebar_playlists(ui));
        } else {
            self.sidebar_playlists(ui);
        }
        sidebar_rule(ui);
        if sidebar_nav(
            ui,
            SidebarGlyph::Material("Headphones"),
            "Listen Together",
            self.page == Page::Together,
        ) {
            self.navigate(&ctx, Page::Together);
        }
        if sidebar_nav(
            ui,
            SidebarGlyph::Material("Settings"),
            "Settings",
            self.page == Page::Settings,
        ) {
            self.navigate(&ctx, Page::Settings);
        }
        ui.add_space(8.0);
    }

    fn sidebar_playlists(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let p = theme::palette(&ctx);
        let order_id = egui::Id::new("library-sidebar-playlist-order-v1");
        let drag_id = egui::Id::new("library-sidebar-playlist-drag");
        let saved = ctx
            .data_mut(|data| data.get_persisted::<Vec<String>>(order_id))
            .unwrap_or_default();
        let entries = std::iter::once(SidebarEntry::Liked)
            .chain(
                self.preferences
                    .local_playlists
                    .iter()
                    .enumerate()
                    .map(|(i, list)| SidebarEntry::Local(i, format!("local:{}", list.id))),
            )
            .chain([SidebarEntry::Downloads, SidebarEntry::Cached])
            .collect();
        let mut entries = sidebar_order(entries, &saved);
        let mut drag = ctx.data(|data| data.get_temp::<RailDrag>(drag_id));
        if let Some(drag) = drag.as_mut()
            && let Some(pointer) = ctx.input(|input| input.pointer.interact_pos())
        {
            drag.delta = pointer.y - drag.start_y;
        }
        let drag_indices = drag.as_ref().and_then(|drag| {
            let from = entries.iter().position(|item| item.key() == drag.key)?;
            Some((
                from,
                drag_destination(from, drag.delta, entries.len()),
                drag.delta,
            ))
        });
        let mut destination = None;
        let mut rows = Vec::with_capacity(entries.len());
        let mut released = false;
        for (index, entry) in entries.iter().enumerate() {
            let (_, row) =
                ui.allocate_space(egui::vec2(ui.available_width(), SIDEBAR_PLAYLIST_HEIGHT));
            let rect = x_inset(row, 8.0, 8.0).shrink2(egui::vec2(0.0, 2.0));
            let handle_rect = egui::Rect::from_center_size(
                rect.right_center() - egui::vec2(26.0, 0.0),
                egui::Vec2::splat(32.0),
            );
            let item_id = ui.id().with(entry.key());
            let response = ui.interact(x_inset(rect, 0.0, 42.0), item_id, egui::Sense::click());
            let handle = ui.interact(handle_rect, item_id.with("drag"), egui::Sense::drag());
            let offset = drag_indices.map_or(0.0, |(from, to, delta)| {
                if index == from {
                    delta
                } else if from < index && index <= to {
                    -SIDEBAR_PLAYLIST_HEIGHT
                } else if to <= index && index < from {
                    SIDEBAR_PLAYLIST_HEIGHT
                } else {
                    0.0
                }
            });
            let dragging = drag_indices.is_some_and(|(from, _, _)| index == from);
            let shift = if dragging || !self.preferences.desktop.animations {
                offset
            } else {
                ctx.animate_value_with_time(item_id.with("shift"), offset, 0.12)
            };

            if handle.drag_started()
                && let Some(origin) = ctx.input(|input| input.pointer.press_origin())
            {
                drag = Some(RailDrag {
                    key: entry.key().to_owned(),
                    start_y: origin.y,
                    delta: ctx
                        .input(|input| input.pointer.interact_pos())
                        .map_or(0.0, |p| p.y - origin.y),
                });
            }
            if handle.drag_stopped() && dragging {
                released = true;
            }
            let cursor = if dragging {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            };
            handle
                .on_hover_cursor(cursor)
                .on_hover_text("Reorder playlist");
            if response.clicked() && drag.is_none() {
                destination = Some(match entry {
                    SidebarEntry::Liked => Page::Liked,
                    SidebarEntry::Local(i, _) => {
                        Page::LocalPlaylist(self.preferences.local_playlists[*i].id.clone())
                    }
                    SidebarEntry::Downloads => Page::Downloads,
                    SidebarEntry::Cached => Page::Cached,
                });
            }
            rows.push((
                index,
                rect.translate(egui::vec2(0.0, shift)),
                response,
                dragging,
            ));
        }
        // Paint the lifted row last, above neighbours as they make room.
        rows.sort_by_key(|(_, _, _, active)| *active);
        for (index, rect, response, dragging) in rows {
            let entry = &entries[index];
            let cache = self.imported_cache.len() + self.native_cache.len();
            let (page, name, detail, glyph, count) = match entry {
                SidebarEntry::Liked => (
                    Page::Liked,
                    "Liked Songs",
                    "Playlist • Auto".into(),
                    PlaylistArt::Builtin {
                        icon: SidebarGlyph::Material("Favorite"),
                        accent: p.primary,
                        container: p.selected,
                        top_alpha: 0.22,
                        bottom_alpha: 0.55,
                        border_alpha: 0.35,
                    },
                    None,
                ),
                SidebarEntry::Downloads => (
                    Page::Downloads,
                    "Downloads",
                    "Playlist • Offline".into(),
                    PlaylistArt::Builtin {
                        icon: SidebarGlyph::Material("Download"),
                        accent: p.secondary,
                        container: p.secondary_container,
                        top_alpha: 0.18,
                        bottom_alpha: 0.5,
                        border_alpha: 0.3,
                    },
                    None,
                ),
                SidebarEntry::Cached => (
                    Page::Cached,
                    "Cached",
                    track_count(cache),
                    PlaylistArt::Builtin {
                        icon: SidebarGlyph::Material("Cached"),
                        accent: p.tertiary,
                        container: p.tertiary_container,
                        top_alpha: 0.18,
                        bottom_alpha: 0.5,
                        border_alpha: 0.3,
                    },
                    Some(cache),
                ),
                SidebarEntry::Local(i, _) => {
                    let list = &self.preferences.local_playlists[*i];
                    let art = if let Some(cover) = &list.cover {
                        let (glyph, image) = self.playlist_artwork.for_cover(&ctx, Some(cover));
                        image.map_or(PlaylistArt::Placeholder(glyph), PlaylistArt::Cover)
                    } else {
                        let covers = collage_covers(&list.tracks);
                        let grid = covers.len() == 4;
                        let badge = egui::Rect::from_center_size(
                            rect.left_center() + egui::vec2(34.0, 0.0),
                            egui::vec2(48.0, 44.0),
                        );
                        let mut tiles = std::array::from_fn(|_| None);
                        if ui.is_rect_visible(badge) {
                            for (index, url) in covers.into_iter().enumerate() {
                                let (tile, _) = collage_tile(badge, index, grid);
                                tiles[index] = self
                                    .thumbnails
                                    .thumbnail(ui, tile, Some(url.as_ref()))
                                    .cloned();
                            }
                        }
                        PlaylistArt::Collage(tiles, grid)
                    };
                    (
                        Page::LocalPlaylist(list.id.clone()),
                        list.name.as_str(),
                        track_count(list.tracks.len()),
                        art,
                        None,
                    )
                }
            };
            let selected = self.page == page;
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, name)
            });
            playlist_sidebar_look(
                ui, rect, &response, glyph, name, &detail, selected, dragging, true, count,
            );
            response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(name);
        }

        if released || !ctx.input(|input| input.pointer.primary_down()) {
            if released
                && let Some((from, to, _)) = drag_indices
                && from != to
            {
                let item = entries.remove(from);
                entries.insert(to, item);
                let keys = entries
                    .iter()
                    .map(|item| item.key().to_owned())
                    .collect::<Vec<_>>();
                ctx.data_mut(|data| data.insert_persisted(order_id, keys));
            }
            ctx.data_mut(|data| {
                data.remove::<RailDrag>(drag_id);
            });
        } else if let Some(drag) = drag {
            ctx.data_mut(|data| data.insert_temp(drag_id, drag));
        }

        ui.add_space(8.0);
        let (head, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), egui::Sense::hover());
        sidebar_label(
            ui,
            x_inset(head, 20.0, 20.0),
            "YouTube Playlists",
            egui::FontId::new(11.0, studio::bold_family()),
            p.muted,
        );
        if let Some(account) = &self.account {
            if account.playlists.is_empty() {
                sidebar_note(ui, "No YouTube playlists yet", p.muted.gamma_multiply(0.5));
            }
            for (id, title) in &account.playlists {
                let page = Page::Playlist {
                    id: id.clone(),
                    title: title.clone(),
                };
                let (id, row) = ui.allocate_space(egui::vec2(ui.available_width(), 68.0));
                let rect = x_inset(row, 8.0, 8.0).shrink2(egui::vec2(0.0, 2.0));
                let response = ui.interact(rect, id, egui::Sense::click());
                let selected = self.page == page;
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::SelectableLabel,
                        true,
                        selected,
                        title,
                    )
                });
                playlist_sidebar_look(
                    ui,
                    rect,
                    &response,
                    PlaylistArt::Placeholder("queue"),
                    title,
                    "Playlist",
                    selected,
                    false,
                    false,
                    None,
                );
                if response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(title)
                    .clicked()
                {
                    destination = Some(page);
                }
            }
        } else {
            sidebar_note(
                ui,
                "Sign in to see your YouTube playlists",
                p.muted.gamma_multiply(0.6),
            );
        }
        ui.add_space(8.0);
        if let Some(page) = destination {
            self.navigate(&ctx, page);
        }
    }

    pub fn collection_page(&mut self, ui: &mut Ui) -> Option<Vec<Track>> {
        let ctx = ui.ctx().clone();
        ui.horizontal_wrapped(|ui| {
            for (label, tab) in [
                ("Tracks", Tab::Tracks),
                ("Playlists", Tab::Playlists),
                ("Artists", Tab::Artists),
                ("Albums", Tab::Albums),
            ] {
                if studio::expressive_chip(ui, label, self.collection.tab == tab) {
                    self.collection.tab = if self.collection.tab == tab {
                        Tab::All
                    } else {
                        tab
                    };
                    self.collection.filter.clear();
                    self.collection.selected = None;
                }
            }
            if studio::settings_chip(ui, "Local music", false) {
                self.navigate(&ctx, Page::Local);
            }
        });
        if self.page != Page::Library {
            return None;
        }
        let browser = &mut self.collection;
        ui.add_space(10.);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut browser.filter)
                    .id(egui::Id::new("library-filter"))
                    .hint_text("Search library")
                    .desired_width(200.)
                    .margin(egui::Margin::symmetric(12, 8)),
            );
            if studio::settings_chip(
                ui,
                if browser.alphabetical {
                    "A – Z"
                } else {
                    "Default order"
                },
                browser.alphabetical,
            ) {
                browser.alphabetical = !browser.alphabetical;
            }
            if matches!(browser.tab, Tab::All | Tab::Playlists)
                && studio::expressive_chip(ui, "+ New playlist", false)
            {
                self.playlist_editor = Some(PlaylistEditor {
                    request_focus: true,
                    ..Default::default()
                });
            }
        });
        ui.add_space(12.);
        let query = browser.filter.trim().to_lowercase();
        let matches = |value: &str| query.is_empty() || value.to_lowercase().contains(&query);
        if !matches!(browser.tab, Tab::Playlists | Tab::All) {
            let mut seen = std::collections::HashSet::new();
            let mut tracks: Vec<_> = self
                .preferences
                .liked
                .iter()
                .chain(
                    self.preferences
                        .local_playlists
                        .iter()
                        .flat_map(|p| &p.tracks),
                )
                .chain(self.preferences.downloads.iter().map(|d| &d.track))
                .filter(|t| {
                    seen.insert(&t.id)
                        && (matches(&t.title)
                            || matches(&t.artist)
                            || t.album.as_deref().is_some_and(matches))
                })
                .cloned()
                .collect();
            if matches!(browser.tab, Tab::Artists | Tab::Albums) {
                if let Some(group_key) = browser.selected.clone() {
                    if ui.button(format!("‹  {}", group_key.0)).clicked() {
                        browser.selected = None;
                        browser.filter.clear();
                        return None;
                    }
                    tracks.retain(|t| group(t, browser.tab).as_ref() == Some(&group_key));
                } else {
                    let mut groups = Vec::new();
                    let mut counts = std::collections::HashMap::new();
                    for key in tracks.iter().filter_map(|track| group(track, browser.tab)) {
                        let count = counts.entry(key.clone()).or_insert(0);
                        if *count == 0 {
                            groups.push(key);
                        }
                        *count += 1;
                    }
                    if browser.alphabetical {
                        groups.sort_by_cached_key(|key| key.0.to_lowercase());
                    }
                    if groups.is_empty() {
                        ui.label("No matching items in your library");
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("library-groups")
                        .show(ui, |ui| {
                            for key in groups {
                                let n = counts[&key];
                                let detail = if key.1.is_empty() {
                                    format!("{n} tracks")
                                } else {
                                    format!("{} · {n} tracks", key.1)
                                };
                                if studio::playlist_row(ui, "♫", &key.0, &detail, false) {
                                    browser.selected = Some(key);
                                    browser.filter.clear();
                                }
                            }
                        });
                    return None;
                }
            }
            if browser.alphabetical {
                tracks.sort_by_cached_key(|t| t.title.to_lowercase());
            }
            return Some(tracks);
        }
        let mut selected = None;
        egui::ScrollArea::vertical()
            .id_salt("collections")
            .show(ui, |ui| {
                let mut any = false;
                for (glyph, label, subtitle, page) in [
                    ("♥", "Liked", "Favorite songs", Page::Liked),
                    ("↓", "Downloaded", "Offline songs", Page::Downloads),
                    ("♫", "Local music", "On this device", Page::Local),
                    ("↻", "Cached", "Cached songs", Page::Cached),
                ] {
                    if matches(label) {
                        any = true;
                        let texture = studio::upstream_library_cover(&ctx, label);
                        if studio::playlist_row_with_cover(
                            ui,
                            glyph,
                            label,
                            subtitle,
                            false,
                            texture.as_ref(),
                        ) {
                            selected = Some(page);
                        }
                    }
                }
                let mut playlists: Vec<_> = self
                    .preferences
                    .local_playlists
                    .iter()
                    .filter(|p| matches(&p.name))
                    .collect();
                if browser.alphabetical {
                    playlists.sort_by_cached_key(|p| p.name.to_lowercase());
                }
                for list in playlists {
                    any = true;
                    let (glyph, image) = self.playlist_artwork.for_cover(&ctx, list.cover.as_ref());
                    if studio::playlist_row_with_cover(
                        ui,
                        glyph,
                        &list.name,
                        &format!("{} songs", list.tracks.len()),
                        false,
                        image,
                    ) {
                        selected = Some(Page::LocalPlaylist(list.id.clone()));
                    }
                }
                if let Some(account) = &self.account {
                    for (id, title) in &account.playlists {
                        if matches(title) {
                            any = true;
                            if studio::playlist_row(ui, "♫", title, "YouTube", false) {
                                selected = Some(Page::Playlist {
                                    id: id.clone(),
                                    title: title.clone(),
                                });
                            }
                        }
                    }
                }
                if browser.tab == Tab::All {
                    let mut artists = std::collections::BTreeMap::new();
                    for track in self
                        .preferences
                        .liked
                        .iter()
                        .chain(
                            self.preferences
                                .local_playlists
                                .iter()
                                .flat_map(|playlist| &playlist.tracks),
                        )
                        .chain(
                            self.preferences
                                .downloads
                                .iter()
                                .map(|download| &download.track),
                        )
                    {
                        if let Some(key) = group(track, Tab::Artists) {
                            if matches(&key.0) {
                                artists.entry(key).or_insert(0usize);
                            }
                        }
                    }
                    for (key, _) in artists {
                        any = true;
                        if studio::playlist_row(ui, "♫", &key.0, "Artist", false) {
                            browser.tab = Tab::Artists;
                            browser.selected = Some(key);
                            browser.filter.clear();
                        }
                    }
                }
                if !any {
                    ui.label("No matching items");
                }
            });
        if let Some(page) = selected {
            self.navigate(&ctx, page);
        }
        None
    }
}
