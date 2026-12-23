use super::{Desktop, Page, Track, TrackAction, egui, format_time, studio, theme};
use egui::{Align2, Color32, FontId, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum OfflinePage {
    Liked,
    Downloads,
    Cached,
}

impl OfflinePage {
    pub(crate) fn from_page(page: &Page) -> Option<Self> {
        match page {
            Page::Liked => Some(Self::Liked),
            Page::Downloads => Some(Self::Downloads),
            Page::Cached => Some(Self::Cached),
            _ => None,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Liked => "Liked Songs",
            Self::Downloads => "Downloads",
            Self::Cached => "Cached",
        }
    }

    fn accent(self, palette: theme::Palette) -> Color32 {
        match self {
            Self::Liked => palette.primary,
            Self::Downloads => palette.tertiary,
            Self::Cached => palette.secondary,
        }
    }
}

struct OfflineRow {
    track: Track,
    cache_path: Option<std::path::PathBuf>,
}

impl Desktop {
    pub(crate) fn offline_page(&mut self, ui: &mut Ui, page: OfflinePage) {
        let p = theme::palette(ui.ctx());
        let rust_download_ids: HashSet<_> = self
            .preferences
            .downloads
            .iter()
            .map(|entry| entry.track.id.as_str())
            .collect();
        let rows: Vec<_> = match page {
            OfflinePage::Liked => self
                .preferences
                .liked
                .iter()
                .cloned()
                .map(|track| OfflineRow {
                    track,
                    cache_path: None,
                })
                .collect(),
            OfflinePage::Downloads => self
                .preferences
                .downloads
                .iter()
                .map(|entry| OfflineRow {
                    track: entry.track.clone(),
                    cache_path: None,
                })
                .collect(),
            OfflinePage::Cached => {
                let mut seen = HashSet::new();
                self.native_cache
                    .iter()
                    .chain(&self.imported_cache)
                    .filter(|entry| seen.insert(entry.track.id.as_str()))
                    .map(|entry| OfflineRow {
                        track: entry.track.clone(),
                        cache_path: Some(entry.path.clone()),
                    })
                    .collect()
            }
        };
        let count = rows.len();
        let noun = if page == OfflinePage::Liked {
            if count == 1 { "track" } else { "tracks" }
        } else if count == 1 {
            "song"
        } else {
            "songs"
        };
        let detail = match page {
            OfflinePage::Liked => format!("{count} {noun}"),
            OfflinePage::Downloads => format!("{count} {noun} · Plays offline"),
            OfflinePage::Cached => {
                let limit = self.preferences.cache_limit_mib;
                if limit == 0 {
                    format!("{count} {noun} · Rust caching disabled")
                } else {
                    format!("{count} {noun} · Rust cache limit {limit} MB")
                }
            }
        };
        let mut open_local = false;
        let mut requested_track = None;
        let mut requested_action = None;
        let mut shuffle = false;
        let action_available = self.download_job.is_none();
        let guest = self.room.guest();

        if page == OfflinePage::Liked {
            liked_header(ui, detail);
            if count > 0 {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    ui.add_space(16.0);
                    if action_pill(ui, "Play", "▶", true) {
                        requested_track = Some(0);
                    }
                    if action_pill(ui, "Shuffle", "shuffle", false) {
                        shuffle = true;
                    }
                });
                ui.add_space(16.0);
            }
        } else {
            open_local = offline_header(ui, page, detail);
            if page == OfflinePage::Downloads
                && (self.download_job.is_some() || self.library_status.is_some())
            {
                ui.horizontal(|ui| {
                    if self.download_job.is_some() {
                        ui.add_space(32.0);
                        ui.spinner();
                        ui.label("Downloading audio…");
                    } else if let Some(status) = self.library_status.as_deref() {
                        ui.add_space(32.0);
                        ui.label(status);
                    }
                });
            }
        }

        if rows.is_empty() {
            let (title, detail) = match page {
                OfflinePage::Liked => ("No liked songs yet", "Like a track to save it here."),
                OfflinePage::Downloads => (
                    "No downloads yet",
                    "Hover over any song and click the download icon",
                ),
                OfflinePage::Cached => (
                    "Nothing cached yet",
                    "Songs are cached automatically as you stream them",
                ),
            };
            empty_state(ui, page, title, detail);
        } else {
            let spacing = if page == OfflinePage::Liked { 4.0 } else { 2.0 };
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.y = spacing;
            egui::ScrollArea::vertical()
                .id_salt(self.page.scroll_id())
                .auto_shrink([false, false])
                .show_rows(ui, 60.0, rows.len(), |ui, range| {
                    for index in range {
                        let entry = &rows[index];
                        let track = &entry.track;
                        let current = page == OfflinePage::Liked
                            && self
                                .current_track
                                .as_ref()
                                .is_some_and(|value| value.id == track.id);
                        let playing = current
                            && self.active
                            && self
                                .player
                                .as_ref()
                                .and_then(|player| player.flag(c"pause"))
                                == Some(false);
                        let inset = if page == OfflinePage::Liked {
                            24.0
                        } else {
                            16.0
                        };
                        let (full, _) = ui
                            .allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
                        let row = Rect::from_min_max(
                            full.min + vec2(inset, 0.0),
                            full.max - vec2(inset, 0.0),
                        );
                        let id = ui.id().with(("offline-row", index));
                        let response = ui.interact(row, id, Sense::click());
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &track.title)
                        });
                        let hover = studio::motion(
                            ui.ctx(),
                            id.with("hover"),
                            response.hovered() || response.has_focus(),
                            0.15,
                        );
                        ui.painter().rect_filled(
                            row,
                            if page == OfflinePage::Liked { 10 } else { 8 },
                            if current {
                                p.selected.gamma_multiply(0.35)
                            } else {
                                p.highest.gamma_multiply(hover)
                            },
                        );
                        if response
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            requested_track = Some(index);
                        }
                        let x = row.left() + 12.0;
                        let y = row.center().y;
                        let index_width = if page == OfflinePage::Liked {
                            40.0
                        } else {
                            28.0
                        };
                        if playing {
                            studio::icon(ui.painter(), pos2(x + 16.0, y), "Ⅱ", p.primary);
                        } else {
                            ui.painter().text(
                                if page == OfflinePage::Liked {
                                    pos2(x + 16.0, y)
                                } else {
                                    pos2(x, y)
                                },
                                if page == OfflinePage::Liked {
                                    Align2::CENTER_CENTER
                                } else {
                                    Align2::LEFT_CENTER
                                },
                                index + 1,
                                FontId::proportional(12.0),
                                if current {
                                    p.primary
                                } else {
                                    p.muted.gamma_multiply(0.6)
                                },
                            );
                        }
                        let art =
                            Rect::from_min_size(pos2(x + index_width, y - 22.0), Vec2::splat(44.0));
                        let radius = if page == OfflinePage::Liked { 8 } else { 6 };
                        if let Some(texture) =
                            self.thumbnails
                                .thumbnail(ui, art, track.cover_url().as_deref())
                        {
                            studio::rounded_artwork(ui, art, texture, radius);
                        } else {
                            ui.painter().rect_filled(art, radius, p.high);
                            studio::icon(
                                ui.painter(),
                                art.center(),
                                "♫",
                                p.muted.gamma_multiply(0.45),
                            );
                        }
                        if page != OfflinePage::Liked {
                            let badge = art.right_bottom() - Vec2::splat(7.0);
                            ui.painter().circle_filled(badge, 7.0, page.accent(p));
                            small_download(ui, badge, 8.0, p.background);
                        }
                        let right = row.right() - 12.0;
                        let metadata_x = if page == OfflinePage::Liked {
                            right
                        } else {
                            right - 116.0
                        };
                        let text_left = art.right()
                            + if page == OfflinePage::Liked {
                                14.0
                            } else {
                                12.0
                            };
                        let text_right = (metadata_x
                            - if page == OfflinePage::Liked {
                                114.0
                            } else {
                                60.0
                            })
                        .max(text_left);
                        let text_painter = ui.painter().with_clip_rect(Rect::from_min_max(
                            pos2(text_left, row.top()),
                            pos2(text_right, row.bottom()),
                        ));
                        text_line(
                            &text_painter,
                            &track.title,
                            pos2(text_left, y - 16.0),
                            text_right - text_left,
                            FontId::new(14.0, studio::bold_family()),
                            if current { p.primary } else { p.text },
                        );
                        text_line(
                            &text_painter,
                            &track.artist,
                            pos2(text_left, y + 1.0),
                            text_right - text_left,
                            FontId::proportional(12.0),
                            p.muted,
                        );
                        let meta = if let Some(path) = &entry.cache_path {
                            path.metadata()
                                .ok()
                                .map(|file| format!("{} MB", file.len() / 1_048_576))
                        } else {
                            track
                                .duration_ms
                                .filter(|&ms| ms > 0)
                                .map(|ms| format_time(ms as f64 / 1000.0))
                        };
                        if let Some(meta) = meta {
                            ui.painter().text(
                                pos2(metadata_x, y),
                                Align2::RIGHT_CENTER,
                                meta,
                                FontId::proportional(12.0),
                                p.muted.gamma_multiply(0.7),
                            );
                        }
                        let more_center = pos2(row.right() + 2.0, y);
                        if page == OfflinePage::Liked {
                            if icon_action(
                                ui,
                                id.with("unlike"),
                                pos2(right - 76.0, y),
                                36.0,
                                "♥",
                                "Unlike",
                                p.tertiary,
                            )
                            .clicked()
                            {
                                requested_action = Some(TrackAction::RemoveLiked(track.id.clone()));
                            }
                        } else {
                            let offline_label = if page == OfflinePage::Downloads {
                                "Play offline"
                            } else {
                                "Play cached"
                            };
                            if icon_action(
                                ui,
                                id.with("play"),
                                pos2(right - 90.0, y),
                                36.0,
                                "▶",
                                offline_label,
                                p.primary,
                            )
                            .clicked()
                            {
                                requested_track = Some(index);
                            }
                            if icon_action(
                                ui,
                                id.with("playlist"),
                                pos2(right - 54.0, y),
                                36.0,
                                "playlist-add",
                                "Add to playlist",
                                p.text,
                            )
                            .clicked()
                            {
                                requested_action = Some(TrackAction::AddToPlaylist(track.clone()));
                            }
                            if page == OfflinePage::Downloads
                                && icon_action(
                                    ui,
                                    id.with("remove"),
                                    pos2(right - 18.0, y),
                                    36.0,
                                    "trash",
                                    "Delete download",
                                    p.tertiary,
                                )
                                .clicked()
                            {
                                requested_action = Some(TrackAction::Undownload(track.id.clone()));
                            }
                        }
                        let more = icon_action(
                            ui,
                            id.with("more"),
                            more_center,
                            24.0,
                            "•••",
                            "More actions",
                            p.muted,
                        );
                        egui::Popup::menu(&more).show(|ui| {
                            ui.set_min_width(178.0);
                            if guest && ui.button("Suggest to host").clicked() {
                                requested_action = Some(TrackAction::Suggest(track.clone()));
                                ui.close();
                            }
                            if ui.button("Add to queue").clicked() {
                                requested_action = Some(TrackAction::Enqueue(track.clone()));
                                ui.close();
                            }
                            if page == OfflinePage::Liked && ui.button("Add to playlist").clicked()
                            {
                                requested_action = Some(TrackAction::AddToPlaylist(track.clone()));
                                ui.close();
                            }
                            if page != OfflinePage::Downloads {
                                if rust_download_ids.contains(track.id.as_str()) {
                                    if ui.button("Remove download").clicked() {
                                        requested_action =
                                            Some(TrackAction::Undownload(track.id.clone()));
                                        ui.close();
                                    }
                                } else if ui
                                    .add_enabled(action_available, egui::Button::new("Download"))
                                    .clicked()
                                {
                                    requested_action = Some(TrackAction::Download(track.clone()));
                                    ui.close();
                                }
                            }
                        });
                    }
                });
        }
        if open_local {
            self.navigate(ui.ctx(), Page::Local);
        } else if let Some(action) = requested_action {
            self.track_action(action);
        } else if shuffle {
            let mut tracks: Vec<_> = rows.into_iter().map(|entry| entry.track).collect();
            shuffle_tracks(&mut tracks);
            self.play_collection_at(&tracks, 0);
        } else if let Some(index) = requested_track {
            if page == OfflinePage::Liked {
                let tracks: Vec<_> = rows.into_iter().map(|entry| entry.track).collect();
                self.play_collection_at(&tracks, index);
            } else if let Some(entry) = rows.get(index) {
                self.play_track(entry.track.clone());
            }
        }
    }
}

fn shuffle_tracks(tracks: &mut [Track]) {
    for end in (1..tracks.len()).rev() {
        let mut random = [0; 8];
        if getrandom::fill(&mut random).is_err() {
            break;
        }
        tracks.swap(
            end,
            (u64::from_le_bytes(random) % (end as u64 + 1)) as usize,
        );
    }
}

fn offline_header(ui: &mut Ui, page: OfflinePage, detail: String) -> bool {
    let p = theme::palette(ui.ctx());
    let accent = page.accent(p);
    let (header, id) = ui.allocate_exact_size(vec2(ui.available_width(), 160.0), Sense::hover());
    let top_color = p.background.lerp_to_gamma(accent, 0.25);
    let mut mesh = egui::Mesh::default();
    for (pos, color) in [
        (header.left_top(), top_color),
        (header.right_top(), top_color),
        (header.right_bottom(), p.background),
        (header.left_bottom(), p.background),
    ] {
        mesh.colored_vertex(pos, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(mesh);
    let left = header.left() + 32.0;
    let icon_center = pos2(left + 24.0, header.top() + 55.0);
    if page == OfflinePage::Cached {
        cloud_download(ui, icon_center, 38.0, accent, p.background);
    } else {
        small_download(ui, icon_center, 34.0, accent);
    }
    ui.painter().text(
        pos2(left, header.top() + 92.0),
        Align2::LEFT_TOP,
        page.title(),
        FontId::new(32.0, studio::bold_family()),
        p.text,
    );
    ui.painter().text(
        pos2(left, header.top() + 130.0),
        Align2::LEFT_TOP,
        detail,
        FontId::proportional(14.0),
        p.muted,
    );
    page == OfflinePage::Downloads && {
        let button = Rect::from_min_size(
            pos2((header.right() - 130.0).max(left), header.top() + 110.0),
            vec2(106.0, 32.0),
        );
        let response = ui.interact(button, id.id.with("local-music"), Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Local music")
        });
        ui.painter().rect_filled(
            button,
            7,
            if response.hovered() {
                p.highest
            } else {
                p.high
            },
        );
        ui.painter().text(
            button.center(),
            Align2::CENTER_CENTER,
            "Local music",
            FontId::proportional(14.0),
            p.text,
        );
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    }
}

fn liked_header(ui: &mut Ui, detail: String) {
    let p = theme::palette(ui.ctx());
    let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 172.0), Sense::hover());
    let icon = Rect::from_min_size(header.left_top() + vec2(28.0, 28.0), Vec2::splat(92.0));
    ui.painter().rect_filled(icon, 10, p.selected);
    heart(ui, icon.center(), 42.0, p.on_selected);
    let x = icon.right() + 20.0;
    ui.painter().text(
        pos2(x, icon.top() + 6.0),
        Align2::LEFT_TOP,
        "YOUR LIBRARY",
        FontId::proportional(12.0),
        p.primary,
    );
    ui.painter().text(
        pos2(x, icon.top() + 25.0),
        Align2::LEFT_TOP,
        "Liked Songs",
        FontId::new(36.0, studio::bold_family()),
        p.text,
    );
    ui.painter().text(
        pos2(x, icon.top() + 69.0),
        Align2::LEFT_TOP,
        detail,
        FontId::proportional(14.0),
        p.muted,
    );
    ui.painter().line_segment(
        [
            pos2(header.left() + 28.0, header.bottom() - 30.0),
            pos2(header.right() - 28.0, header.bottom() - 30.0),
        ],
        Stroke::new(1.0_f32, p.outline_variant.gamma_multiply(0.48)),
    );
}

fn empty_state(ui: &mut Ui, page: OfflinePage, title: &str, detail: &str) {
    let p = theme::palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let center = rect.center();
    let symbol = center - vec2(0.0, 52.0);
    let muted = p.muted.gamma_multiply(0.30);
    match page {
        OfflinePage::Liked => heart(ui, symbol, 64.0, muted),
        OfflinePage::Downloads => small_download(ui, symbol, 64.0, muted),
        OfflinePage::Cached => cloud_download(ui, symbol, 64.0, muted, p.background),
    }
    ui.painter().text(
        center + vec2(0.0, 10.0),
        Align2::CENTER_CENTER,
        title,
        FontId::new(17.0, studio::bold_family()),
        p.text,
    );
    ui.painter().text(
        center + vec2(0.0, 34.0),
        Align2::CENTER_CENTER,
        detail,
        FontId::proportional(14.0),
        p.muted,
    );
}

fn action_pill(ui: &mut Ui, label: &str, icon: &str, filled: bool) -> bool {
    let p = theme::palette(ui.ctx());
    let width = if filled { 102.0 } else { 120.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 48.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let hover = studio::motion(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered() || response.has_focus(),
        0.15,
    );
    let foreground = if filled { p.on_primary } else { p.primary };
    let background = if filled {
        p.primary.lerp_to_gamma(p.on_selected, hover * 0.12)
    } else {
        p.primary.gamma_multiply(hover * 0.08)
    };
    ui.painter().rect(
        rect,
        24,
        background,
        if filled {
            Stroke::NONE
        } else {
            Stroke::new(1.0_f32, p.outline)
        },
        egui::StrokeKind::Inside,
    );
    studio::icon(
        ui.painter(),
        rect.left_center() + vec2(24.0, 0.0),
        icon,
        foreground,
    );
    ui.painter().text(
        rect.center() + vec2(8.0, 0.0),
        Align2::CENTER_CENTER,
        label,
        FontId::new(14.0, studio::bold_family()),
        foreground,
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn icon_action(
    ui: &Ui,
    id: egui::Id,
    center: egui::Pos2,
    size: f32,
    icon: &str,
    label: &str,
    color: Color32,
) -> egui::Response {
    let p = theme::palette(ui.ctx());
    let response = ui.interact(
        Rect::from_center_size(center, Vec2::splat(size)),
        id,
        Sense::click(),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let hover = studio::motion(
        ui.ctx(),
        id.with("hover"),
        response.hovered() || response.has_focus(),
        0.15,
    );
    ui.painter()
        .circle_filled(center, size * 0.5, p.highest.gamma_multiply(hover));
    studio::icon(ui.painter(), center, icon, color);
    response
        .on_hover_text(label)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn text_line(
    painter: &egui::Painter,
    text: &str,
    position: egui::Pos2,
    width: f32,
    font: FontId,
    color: Color32,
) {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width);
    job.wrap.max_rows = 1;
    painter.galley(position, painter.layout_job(job), color);
}

fn small_download(ui: &Ui, center: egui::Pos2, size: f32, tint: Color32) {
    let q = |x: f32, y: f32| center + vec2(x, y) * size;
    ui.painter().rect_filled(
        Rect::from_min_max(q(-0.17, -0.48), q(0.17, -0.12)),
        size * 0.06,
        tint,
    );
    ui.painter().add(egui::Shape::convex_polygon(
        vec![q(0.34, -0.13), q(0.0, 0.25), q(-0.34, -0.13)],
        tint,
        Stroke::NONE,
    ));
    ui.painter().line_segment(
        [q(-0.36, 0.45), q(0.36, 0.45)],
        Stroke::new(size * 0.11, tint),
    );
}

fn cloud_download(ui: &Ui, center: egui::Pos2, size: f32, color: Color32, ink: Color32) {
    let painter = ui.painter();
    let q = |x: f32, y: f32| center + vec2(x, y) * size;
    painter.rect_filled(
        Rect::from_min_max(q(-0.38, 0.0), q(0.36, 0.32)),
        size * 0.12,
        color,
    );
    painter.circle_filled(q(-0.32, 0.09), size * 0.23, color);
    painter.circle_filled(q(0.32, 0.11), size * 0.21, color);
    painter.circle_filled(q(-0.03, -0.05), size * 0.35, color);
    small_download(ui, q(0.04, 0.01), size * 0.42, ink);
}

fn heart(ui: &Ui, center: egui::Pos2, size: f32, tint: Color32) {
    let painter = ui.painter();
    let q = |x: f32, y: f32| center + vec2(x, y) * size;
    for x in [-0.22, 0.22] {
        painter.circle_filled(q(x, -0.15), size * 0.26, tint);
    }
    painter.add(egui::Shape::convex_polygon(
        vec![
            q(-0.48, -0.12),
            q(0.48, -0.12),
            q(0.43, 0.09),
            q(0.0, 0.44),
            q(-0.43, 0.09),
        ],
        tint,
        Stroke::NONE,
    ));
}
