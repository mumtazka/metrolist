use super::{Desktop, Page, TrackAction, catalog, format_time, studio, theme};
use catalog::{Category, Item, Track};
use eframe::egui::{
    self, Align, Color32, FontId, Id, Layout, Rect, Response, RichText, Sense, Stroke, StrokeKind,
    Ui, UiBuilder, Vec2, vec2,
};

const FILTERS: [Option<Category>; 5] = [
    None,
    Some(Category::Song),
    Some(Category::Album),
    Some(Category::Artist),
    Some(Category::Playlist),
];
const ROW_HEIGHT: f32 = 64.0;
const ROW_INSET: f32 = 12.0;
const THUMBNAIL: f32 = 48.0;
const ART_GAP: f32 = 14.0;
const ACTION_SIZE: f32 = 36.0;
const ROW_MOTION: f32 = 0.15;

pub(super) enum SearchAction {
    Open(Item),
    Track(TrackAction),
}

impl Desktop {
    pub(super) fn kotlin_search_results(&mut self, ui: &mut Ui, query: &str) {
        if self.pending.is_some() || self.search_due.is_some() {
            search_status(ui, |ui| {
                ui.add(egui::Spinner::new().size(40.0));
            });
            return;
        }
        if let Err(error) = &self.results {
            let error = error.clone();
            let mut retry = false;
            search_status(ui, |ui| {
                ui.label(
                    RichText::new("Couldn’t load search results")
                        .size(16.0)
                        .strong(),
                )
                .on_hover_text(error);
                retry = ui.link("Retry").clicked();
            });
            if retry {
                self.load(ui.ctx(), self.page.clone());
            }
            return;
        }
        if self.sections.iter().all(|section| section.items.is_empty())
            && self.search_category.is_none()
        {
            empty_results(ui);
            return;
        }

        studio::heading(ui, format!("Results for \"{query}\""), 20.0);
        ui.add_space(10.0);
        let mut filter = self.search_category;
        egui::ScrollArea::horizontal()
            .id_salt("search-category-strip")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add_space(17.0);
                    for category in FILTERS {
                        let selected = filter == category;
                        if filter_chip(ui, category.map_or("All", Category::label), selected)
                            .clicked()
                        {
                            filter = if selected { None } else { category };
                        }
                    }
                    ui.add_space(8.0);
                });
                ui.add_space(6.0);
            });
        if filter != self.search_category {
            self.select_search_category(ui.ctx(), filter);
        }
        ui.add_space(12.0);

        if self.filter_request.is_some() {
            search_status(ui, |ui| {
                ui.add(egui::Spinner::new().size(40.0));
            });
            return;
        }
        let sections = match &self.filtered_results {
            Some(Ok(results)) => results,
            Some(Err(error)) => {
                ui.label(error);
                if ui.button("Retry").clicked() {
                    let category = self.search_category.take();
                    self.select_search_category(ui.ctx(), category);
                }
                return;
            }
            None => &self.sections,
        };
        let playing = self.active
            && self
                .player
                .as_ref()
                .and_then(|player| player.flag(c"pause"))
                == Some(false);
        let playing_id = if playing {
            self.current_track.as_ref().map(|track| track.id.as_str())
        } else {
            None
        };
        let mut action = None;
        let mut has_items = false;
        let mut seen = std::collections::HashSet::new();
        let height = if self.paging.next.is_some() {
            (ui.available_height() - 54.0).max(96.0)
        } else {
            ui.available_height()
        };
        egui::ScrollArea::vertical()
            .max_height(height)
            .id_salt((
                self.page.scroll_id(),
                self.search_category,
                "compose-results",
            ))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (section_index, section) in sections.iter().enumerate() {
                    let items = section
                        .items
                        .iter()
                        .filter(|item| {
                            self.preferences.content_filters.allows(item)
                                && self.search_category.is_none_or(|category| {
                                    category == item.category() && seen.insert(item.parts().0)
                                })
                        })
                        .collect::<Vec<_>>();
                    if items.is_empty() {
                        continue;
                    }
                    has_items = true;
                    if self.search_category.is_none() {
                        ui.add_space(8.0);
                        studio::heading(ui, &section.title, 16.0);
                        ui.add_space(6.0);
                    }
                    for (index, item) in items.into_iter().enumerate() {
                        let song_is_playing =
                            playing_id == Some(item.parts().0) && matches!(item, Item::Song(_));
                        let row_id = ui.id().with((section_index, index, item.parts().0));
                        if let Some(selection) = search_row(
                            ui,
                            row_id,
                            item,
                            song_is_playing,
                            &mut self.thumbnails,
                            &self.preferences,
                            self.download_job.is_some(),
                            self.room.guest(),
                        ) {
                            action = Some(selection);
                        }
                    }
                }
            });
        self.more_metadata_button(ui);
        if !has_items {
            empty_results(ui);
        }
        match action {
            Some(SearchAction::Track(action)) => self.track_action(action),
            Some(SearchAction::Open(Item::Song(track))) => self.play_search_track(track),
            Some(SearchAction::Open(Item::Browse {
                category,
                id,
                title,
                ..
            })) => {
                self.navigate(
                    ui.ctx(),
                    Page::Browse {
                        category,
                        id,
                        title,
                    },
                );
            }
            None => {}
        }
    }
}

fn filter_chip(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let p = theme::palette(ui.ctx());
    let color = if selected { p.on_selected } else { p.text };
    let caption = ui
        .painter()
        .layout_no_wrap(label.into(), FontId::proportional(12.0), color);
    // Keep Compose's measured widths as minimums, while allowing custom fonts
    // to grow the chip instead of clipping the label or selected check mark.
    let minimum_width = match label {
        "All" => 44.0_f32,
        "Songs" => 70.0,
        "Albums" => 79.0,
        "Artists" => 73.0,
        "Playlists" => 84.0,
        _ => 0.0,
    };
    let width = (caption.size().x + 28.0).max(minimum_width) + if selected { 20.0 } else { 0.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, true, selected, label)
    });
    let hover = studio::motion(
        ui.ctx(),
        response.id.with("filter-hover"),
        response.hovered() || response.has_focus(),
        ROW_MOTION,
    );
    let state_layer = if response.is_pointer_button_down_on() {
        0.12
    } else {
        0.08 * hover
    };
    let fill = if selected {
        p.selected.lerp_to_gamma(p.on_selected, state_layer)
    } else {
        p.container.lerp_to_gamma(p.text, state_layer)
    };
    ui.painter()
        .rect(rect, 16, fill, Stroke::NONE, StrokeKind::Inside);
    if selected {
        studio::material_icon(
            ui.painter(),
            egui::pos2(rect.left() + 16.0, rect.center().y),
            "Check",
            16.0,
            color,
        );
    }
    let offset = if selected { 12.0 } else { 0.0 };
    let origin = rect.center() + vec2(offset, 0.0) - caption.size() * 0.5;
    ui.painter().galley(origin, caption, color);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn search_status(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let rect = ui.available_rect_before_wrap();
    // Compose centers the status column in the available results pane.
    let size = vec2(rect.width(), 124.0_f32.min(rect.height()));
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(Rect::from_center_size(rect.center(), size))
            .layout(Layout::top_down(Align::Center)),
        content,
    );
}

fn empty_results(ui: &mut Ui) {
    let p = theme::palette(ui.ctx());
    search_status(ui, |ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
        let ink = p.muted.gamma_multiply(0.5);
        if !studio::material_icon(ui.painter(), rect.center(), "SearchOff", 64.0, ink) {
            studio::icon(ui.painter(), rect.center(), "⌕", ink);
        }
        ui.add_space(16.0);
        ui.label(RichText::new("No results found").size(16.0).color(p.muted));
    });
}

pub(super) fn search_row(
    ui: &mut Ui,
    id: Id,
    item: &Item,
    playing: bool,
    thumbnails: &mut studio::ArtworkCache,
    preferences: &super::Preferences,
    downloading: bool,
    guest: bool,
) -> Option<SearchAction> {
    let p = theme::palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let (_, title, detail, url) = item.parts();
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
    let hovered = ui.rect_contains_pointer(rect);
    // Animate through state changes rather than popping directly to the currently hovered color.
    let hover = studio::motion(
        ui.ctx(),
        id.with("hover"),
        hovered || response.has_focus(),
        ROW_MOTION,
    );
    let active = studio::motion(ui.ctx(), id.with("playing"), playing, ROW_MOTION);
    let fill = p
        .highest
        .gamma_multiply(hover)
        .lerp_to_gamma(p.selected.gamma_multiply(0.45), active);
    if hover > 0.0 || active > 0.0 {
        ui.painter().rect_filled(rect, 10, fill);
    }
    let inset = rect.shrink2(vec2(ROW_INSET, 0.0));
    let art = Rect::from_center_size(
        egui::pos2(inset.left() + THUMBNAIL * 0.5, rect.center().y),
        Vec2::splat(THUMBNAIL),
    );
    let track = if let Item::Song(track) = item {
        Some(track)
    } else {
        None
    };
    let radius = if item.category() == Category::Artist {
        24
    } else {
        8
    };
    let song_art = track.and_then(Track::cover_url);
    if let Some(texture) = thumbnails.thumbnail(ui, art, song_art.as_deref().or(url)) {
        studio::rounded_artwork(ui, art, texture, radius);
    } else {
        ui.painter().rect_filled(art, radius, p.highest);
        let (material, fallback) = match item.category() {
            Category::Song => ("MusicNote", "note"),
            Category::Artist => ("Person", "person"),
            Category::Album => ("Album", "record"),
            Category::Playlist => ("QueueMusic", "queue"),
        };
        if !studio::material_icon(ui.painter(), art.center(), material, 24.0, p.muted) {
            studio::icon(ui.painter(), art.center(), fallback, p.muted);
        }
    }
    if playing {
        ui.painter()
            .rect_filled(art, radius, Color32::BLACK.gamma_multiply(0.45));
        let animate = ui.ctx().style().animation_time > 0.0;
        let time = ui.input(|input| input.time) as f32;
        for (i, height) in [8.0, 16.0, 11.0].into_iter().enumerate() {
            let height = if animate {
                6.0 + ((time * 13.0 + i as f32 * 1.7).sin() * 0.5 + 0.5) * 12.0
            } else {
                height
            };
            // Compose's canvas has three centered 3dp bars with a 3dp gap
            // and a 2dp corner radius, within an 18dp-high envelope.
            let bottom = art.center() + vec2((i as f32 - 1.0) * 6.0, 9.0);
            ui.painter().rect_filled(
                Rect::from_min_size(bottom - vec2(1.5, height), vec2(3.0, height)),
                2,
                p.primary,
            );
        }
        if animate {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
        }
    }

    let mut action = if response.clicked() {
        Some(SearchAction::Open(item.clone()))
    } else {
        None
    };
    let mut right = inset.right();
    let show_tools = hovered
        || response.has_focus()
        || ui.ctx().data(|data| {
            data.get_temp::<bool>(id.with("actions-focus"))
                .unwrap_or(false)
        });
    let mut any_focus = false;
    if let Some(track) = track {
        let downloaded = preferences
            .downloads
            .iter()
            .any(|entry| entry.track.id == track.id);
        let extras = guest || downloaded;
        if show_tools {
            let icon_count = if extras { 5.0 } else { 4.0 };
            let step = ((inset.width() - 120.0) / icon_count).clamp(24.0, ACTION_SIZE);
            let buttons = [
                ("queue", "Add to queue", true),
                ("playlist-add", "Add to playlist", true),
                (
                    if downloaded {
                        "download-complete"
                    } else {
                        "↓"
                    },
                    if downloaded { "Downloaded" } else { "Download" },
                    !downloaded && !downloading,
                ),
                ("▶", "Play now", true),
            ];
            for (index, (icon, label, enabled)) in buttons.into_iter().enumerate().rev() {
                let button = search_action_button(
                    ui,
                    id.with(("tool", index)),
                    &mut right,
                    rect.center().y,
                    step,
                    icon,
                    label,
                    enabled,
                );
                any_focus |= button.has_focus();
                if button.clicked() {
                    action = Some(match index {
                        0 => SearchAction::Track(TrackAction::Enqueue(track.clone())),
                        1 => SearchAction::Track(TrackAction::AddToPlaylist(track.clone())),
                        2 => SearchAction::Track(TrackAction::Download(track.clone())),
                        _ => SearchAction::Open(item.clone()),
                    });
                }
            }
            if extras {
                let more = search_action_button(
                    ui,
                    id.with("more"),
                    &mut right,
                    rect.center().y,
                    step,
                    "•••",
                    "More actions",
                    true,
                );
                any_focus |= more.has_focus()
                    || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&more));
                egui::Popup::menu(&more).show(|ui| {
                    if let Some(extra) = search_extras(ui, track, guest, downloaded) {
                        action = Some(SearchAction::Track(extra));
                    }
                });
            }
            right -= 4.0;
        }
        if extras {
            response.context_menu(|ui| {
                if let Some(extra) = search_extras(ui, track, guest, downloaded) {
                    action = Some(SearchAction::Track(extra));
                }
            });
        }
        if let Some(ms) = track.duration_ms {
            let time = format_time(ms as f64 / 1000.0);
            let caption = ui.painter().layout_no_wrap(
                time,
                FontId::proportional(12.0),
                p.muted.gamma_multiply(0.7),
            );
            right -= caption.size().x;
            let y = rect.center().y - caption.size().y * 0.5;
            ui.painter().galley(egui::pos2(right, y), caption, p.muted);
            right -= 8.0;
        }
    }
    ui.ctx()
        .data_mut(|data| data.insert_temp(id.with("actions-focus"), any_focus));

    let subtitle = match item {
        Item::Song(track) => {
            if track.artist.is_empty() {
                "Song".into()
            } else {
                format!("Song · {}", track.artist)
            }
        }
        Item::Browse {
            category: Category::Artist,
            ..
        } => "Artist".into(),
        Item::Browse { category, .. } => {
            if detail.is_empty() || detail.eq_ignore_ascii_case(category.singular()) {
                category.singular().into()
            } else {
                format!("{} · {detail}", category.singular())
            }
        }
    };
    let left = art.right() + ART_GAP;
    if right > left {
        let bounds = Rect::from_min_max(
            egui::pos2(left, rect.center().y - 20.0),
            egui::pos2(right, rect.center().y + 22.0),
        );
        let mut content = ui.new_child(
            UiBuilder::new()
                .max_rect(bounds)
                .layout(Layout::top_down(Align::Min)),
        );
        content.set_max_width(bounds.width());
        content.spacing_mut().item_spacing.y = 0.0;
        let title_color = if playing {
            p.primary
        } else if ui.visuals().dark_mode {
            p.text.lerp_to_gamma(Color32::WHITE, 0.28)
        } else {
            p.text
        };
        let title = RichText::new(title)
            .font(FontId::new(16.0, studio::bold_family()))
            .color(title_color);
        content.add(egui::Label::new(title).truncate());
        content.add(egui::Label::new(RichText::new(subtitle).size(12.0).color(p.muted)).truncate());
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
    action
}

fn search_action_button(
    ui: &Ui,
    id: Id,
    right: &mut f32,
    y: f32,
    size: f32,
    icon: &str,
    label: &str,
    enabled: bool,
) -> Response {
    let bounds = Rect::from_center_size(egui::pos2(*right - size * 0.5, y), Vec2::splat(size));
    *right -= size;
    let response = ui.interact(
        bounds,
        id,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    let p = theme::palette(ui.ctx());
    let hover = studio::motion(
        ui.ctx(),
        id.with("hover"),
        enabled && (response.hovered() || response.has_focus()),
        ROW_MOTION,
    );
    let state_layer = if enabled && response.is_pointer_button_down_on() {
        0.12
    } else {
        0.08 * hover
    };
    if state_layer > 0.0 {
        ui.painter().circle_filled(
            bounds.center(),
            size * 0.5,
            p.muted.gamma_multiply(state_layer),
        );
    }
    let (material, glyph_size, tint) = match icon {
        "queue" => ("QueueMusic", 20.0, p.muted),
        "playlist-add" => ("PlaylistAdd", 20.0, p.muted),
        "download-complete" => ("DownloadDone", 20.0, p.primary),
        "↓" => (
            "Download",
            20.0,
            if enabled {
                p.muted
            } else {
                p.muted.gamma_multiply(0.38)
            },
        ),
        "▶" => ("PlayArrow", 18.0, p.text),
        // Rust-only overflow stays accessible without shifting the four shared actions.
        "•••" => ("MoreHoriz", 24.0, p.muted),
        _ => ("", 20.0, p.muted),
    };
    if !studio::material_icon(ui.painter(), bounds.center(), material, glyph_size, tint) {
        studio::icon(ui.painter(), bounds.center(), icon, tint);
    }
    response.on_hover_text(label)
}

fn search_extras(ui: &mut Ui, track: &Track, guest: bool, downloaded: bool) -> Option<TrackAction> {
    if guest && ui.button("Suggest to host").clicked() {
        ui.close();
        return Some(TrackAction::Suggest(track.clone()));
    }
    if downloaded && ui.button("Remove download").clicked() {
        ui.close();
        return Some(TrackAction::Undownload(track.id.clone()));
    }
    None
}
