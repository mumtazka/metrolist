use super::*;
use crate::theme;
use egui::{RichText, TextEdit, Ui};

#[derive(Clone, Copy)]
pub(super) enum SettingsSubpage {
    Server,
    Blocked,
    Help,
}

fn input(ui: &mut Ui, id: &str, text: &mut String, hint: &str, max: usize) -> bool {
    let p = theme::palette(ui.ctx());
    let result = egui::Frame::new()
        .fill(p.container)
        .corner_radius(14)
        .inner_margin(egui::Margin::symmetric(14, 11))
        .show(ui, |ui| {
            ui.add(
                TextEdit::singleline(text)
                    .id(egui::Id::new(id))
                    .frame(false)
                    .hint_text(hint)
                    .char_limit(max)
                    .desired_width(ui.available_width()),
            )
        });
    let focused = result.inner.has_focus();
    let alpha = studio::motion(ui.ctx(), result.inner.id.with("focus"), focused, 0.18);
    ui.painter().rect_stroke(
        result.response.rect,
        14,
        egui::Stroke::new(
            1_f32 + alpha,
            if focused {
                p.primary
            } else {
                p.outline_variant
            },
        ),
        egui::StrokeKind::Inside,
    );
    result.inner.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

fn hero(ui: &mut Ui) {
    let p = theme::palette(ui.ctx());
    ui.horizontal(|ui| {
        let width = ui.available_width();
        ui.allocate_ui_with_layout(
            egui::vec2((width - 100.).max(120.), 104.),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                ui.set_min_width((width - 100.).max(120.));
                studio::heading(ui, "Listen\nTogether", 30.);
                ui.label(
                    RichText::new("Listen to music with friends in real time.").color(p.muted),
                );
            },
        );
        let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(80.), egui::Sense::hover());
        let t = studio::motion(
            ui.ctx(),
            response.id.with("group"),
            response.hovered(),
            0.32,
        );
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(rect.center(), p.selected);
        for i in 0..=144 {
            let a = std::f32::consts::TAU * i as f32 / 144.;
            let radius = 36. + 2.6 * (9. * a).cos();
            mesh.colored_vertex(
                rect.center() + egui::Vec2::angled(a + 0.34 * t) * radius,
                p.selected,
            );
            if i > 0 {
                mesh.add_triangle(0, i, i + 1);
            }
        }
        ui.painter().add(mesh);
        for x in [-8., 8.] {
            let center = rect.center() + egui::vec2(x, -6.);
            ui.painter()
                .circle_stroke(center, 5., egui::Stroke::new(2.6_f32, p.on_selected));
            ui.painter().add(egui::Shape::line(
                (0..=20)
                    .map(|i| {
                        let a = i as f32 * std::f32::consts::PI / 20.;
                        center + egui::vec2(8. * a.cos(), 18. - 9. * a.sin())
                    })
                    .collect(),
                egui::Stroke::new(2.6_f32, p.on_selected),
            ));
        }
    });
    ui.add_space(12.);
}
impl Desktop {
    pub fn room_prompt(&mut self, ctx: &egui::Context) {
        let Some(track) = self.room.proposed.as_ref() else {
            return;
        };
        if !self.room.guest() {
            self.room.proposed = None;
            return;
        }
        let mut accept = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::new("room-propose")).show(ctx, |ui| {
            ui.set_max_width(360.);
            studio::heading(ui, "Suggest to host?", 22.);
            ui.label("The host controls playback. Send this song for approval?");
            ui.add_space(8.);
            ui.add(egui::Label::new(RichText::new(&track.title).strong()).truncate());
            ui.add(egui::Label::new(&track.artist).truncate());
            ui.add_space(10.);
            ui.horizontal(|ui| {
                cancel = studio::dialog_button(ui, "Cancel", true, false).clicked();
                accept = studio::dialog_button(ui, "Suggest", true, true).clicked();
            });
        });
        if accept && let Some(track) = self.room.proposed.take() {
            self.room.suggest(&track);
        } else if cancel || modal.should_close() {
            self.room.proposed = None;
        }
    }
    pub fn room_settings(&mut self, ui: &mut Ui) {
        let opt = &mut self.preferences.together;
        let can_change_server = self.room.connection.is_none() && self.room.retries == 0;
        if let Some(page) = self.room.settings_subpage {
            if studio::dialog_button(ui, "Back to Listen Together settings", true, false).clicked()
            {
                self.room.settings_subpage = None;
                return;
            }
            match page {
                SettingsSubpage::Server => {
                    studio::heading(ui, "Server URL", 24.);
                    studio::settings_card(ui, 0, 1, |ui| {
                        ui.add_enabled_ui(can_change_server, |ui| {
                            input(ui, "room-server", &mut opt.server, DEFAULT_SERVER, 512);
                            if studio::dialog_button(
                                ui,
                                "Use default server",
                                opt.server != DEFAULT_SERVER,
                                false,
                            )
                            .clicked()
                            {
                                opt.server = DEFAULT_SERVER.into();
                            }
                        });
                        if !can_change_server {
                            ui.weak("Leave the room to change servers.");
                        }
                    });
                }
                SettingsSubpage::Blocked => {
                    studio::heading(ui, "Blocked users", 24.);
                    if opt.blocked.is_empty() {
                        ui.weak("No blocked users");
                    }
                    let total = opt.blocked.len();
                    let mut index = 0;
                    opt.blocked.retain(|name| {
                        let mut unblock = false;
                        studio::settings_card(ui, index, total, |ui| {
                            ui.horizontal(|ui| {
                                ui.add(egui::Label::new(name).truncate());
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        unblock = studio::dialog_button(ui, "Unblock", true, false)
                                            .clicked();
                                    },
                                );
                            });
                        });
                        index += 1;
                        !unblock
                    });
                }
                SettingsSubpage::Help => {
                    studio::heading(ui, "How it works", 24.);
                    ui.label("Create a room and share its code. Friends enter the code from the Join tab.");
                    ui.label("The host controls playback. Guests can suggest songs from a song’s More menu.");
                }
            }
            return;
        }
        studio::eyebrow(ui, "LISTEN TOGETHER");
        studio::eyebrow(ui, "ACCOUNT");
        studio::settings_card(ui, 0, 2, |ui| {
            ui.label("Username");
            input(ui, "settings-room-name", &mut opt.name, "Not set", 32);
        });
        studio::settings_card(ui, 1, 2, |ui| {
            if studio::nav(ui, "⚙", "Server", false, false) {
                self.room.settings_subpage = Some(SettingsSubpage::Server);
            }
            ui.add(
                egui::Label::new(if opt.server == DEFAULT_SERVER {
                    "Default server"
                } else {
                    opt.server.as_str()
                })
                .truncate(),
            );
        });
        ui.add_space(12.);
        studio::eyebrow(ui, "SETTINGS");
        for (index, (label, description, flag)) in [
            ("Auto-approve join requests", "", &mut opt.auto_join),
            (
                "Auto-approve song suggestions",
                "Add suggested tracks to the room queue automatically",
                &mut opt.auto_suggest,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            studio::settings_card(ui, index, 4, |ui| {
                studio::settings_row(ui, "⚙", label, description, |ui| {
                    studio::switch(ui, label, flag)
                });
            });
        }
        for (index, (label, page)) in [
            ("Blocked users", SettingsSubpage::Blocked),
            ("How it works", SettingsSubpage::Help),
        ]
        .into_iter()
        .enumerate()
        {
            studio::settings_card(ui, index + 2, 4, |ui| {
                if studio::nav(ui, "⚙", label, false, false) {
                    self.room.settings_subpage = Some(page);
                }
            });
        }
        ui.add_space(16.);
    }
    pub fn together_page(&mut self, ui: &mut Ui) {
        let split = ui.available_width() >= 840.
            || (ui.available_width() >= 600. && ui.available_height() < 480.);
        let width = ui.available_width().min(if split { 1400. } else { 680. });
        egui::ScrollArea::vertical()
            .id_salt("together-scroll")
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.set_width(width);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(width);
                        if self.room.settings {
                            if self.room.settings_subpage.is_none()
                                && studio::dialog_button(ui, "Back", true, false).clicked()
                            {
                                self.room.settings = false;
                                self.room.settings_subpage = None;
                            }
                            self.room_settings(ui);
                        } else if self.room.code.is_empty() && self.room.retries == 0 {
                            if split {
                                ui.spacing_mut().item_spacing.x = 32.;
                                ui.columns(2, |cols| {
                                    tabs(&mut cols[0], &mut self.room.join);
                                    self.lobby(&mut cols[1]);
                                });
                            } else {
                                tabs(ui, &mut self.room.join);
                                ui.add_space(16.);
                                self.lobby(ui);
                            }
                        } else {
                            if split && self.room.retries == 0 && !self.room.code.is_empty() {
                                ui.spacing_mut().item_spacing.x = 32.;
                                ui.columns(2, |cols| {
                                    cols[0].spacing_mut().item_spacing.x = 8.;
                                    cols[1].spacing_mut().item_spacing.x = 8.;
                                    self.room_card(&mut cols[0]);
                                    if self.room.connection.is_some() {
                                        self.room_player(&mut cols[0]);
                                        self.room_people(&mut cols[1]);
                                        self.room_settings_link(&mut cols[1]);
                                    }
                                });
                            } else {
                                self.room_card(ui);
                                if !self.room.code.is_empty() && self.room.retries == 0 {
                                    self.room_people(ui);
                                    self.room_player(ui);
                                    self.room_settings_link(ui);
                                }
                            }
                        }
                    });
                });
            });
    }
    fn lobby(&mut self, ui: &mut Ui) {
        let room = &mut self.room;
        let opt = &mut self.preferences.together;
        let p = theme::palette(ui.ctx());
        ui.spacing_mut().item_spacing.x = 8.;
        let connecting = room.connection.is_some();
        let phase = studio::motion(ui.ctx(), ui.id().with("room-form"), room.join, 0.24);
        let progress = if room.join { phase } else { 1. - phase };
        ui.scope(|ui| {
            ui.multiply_opacity(0.35 + 0.65 * progress);
            ui.add_space((1. - progress) * 9.);
            let (title, hint) = if room.join {
                (
                    "Enter the room code",
                    "Ask your friend for the 8-character code.",
                )
            } else {
                (
                    "Host a room",
                    "Start a session and share the code. Friends hear what you play, live.",
                )
            };
            studio::heading(ui, title, 23.);
            ui.label(RichText::new(hint).color(p.muted));
            ui.add_space(14.);
            egui::Frame::new()
                .fill(p.container)
                .corner_radius(24)
                .inner_margin(egui::Margin::symmetric(16, 14))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 44.),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            let (avatar, _) = ui
                                .allocate_exact_size(egui::Vec2::splat(44.), egui::Sense::hover());
                            ui.painter().circle_filled(avatar.center(), 22., p.selected);
                            if let Some(initial) = opt.name.trim().chars().next() {
                                ui.painter().text(
                                    avatar.center(),
                                    egui::Align2::CENTER_CENTER,
                                    initial.to_uppercase().to_string(),
                                    egui::FontId::new(16., studio::bold_family()),
                                    p.on_selected,
                                );
                            }
                            let text_width =
                                (ui.available_width() - 72. - ui.spacing().item_spacing.x).max(0.);
                            ui.allocate_ui_with_layout(
                                egui::vec2(text_width, 0.),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    ui.set_width(text_width);
                                    let name = if opt.name.trim().is_empty() {
                                        "Not set"
                                    } else {
                                        opt.name.as_str()
                                    };
                                    ui.add(
                                        egui::Label::new(RichText::new(name).size(16.).strong())
                                            .truncate(),
                                    );
                                    ui.label(RichText::new("Username").size(12.).color(p.muted));
                                },
                            );
                            if ui
                                .add_sized(
                                    [72., 40.],
                                    egui::Button::new("Edit")
                                        .corner_radius(20)
                                        .fill(egui::Color32::TRANSPARENT)
                                        .stroke(egui::Stroke::new(1_f32, p.outline_variant)),
                                )
                                .clicked()
                            {
                                room.username_draft = Some(opt.name.clone());
                            }
                        },
                    );
                });
            if let Some(draft) = room.username_draft.as_mut() {
                let modal = egui::Modal::new(egui::Id::new("room-username")).show(ui.ctx(), |ui| {
                    ui.set_width(340.);
                    studio::heading(ui, "Username", 23.);
                    ui.add_space(10.);
                    let submit = input(ui, "room-name", draft, "Enter a username", 32);
                    ui.add_space(12.);
                    let enabled = !draft.trim().is_empty();
                    ui.horizontal(|ui| {
                        let cancel = studio::dialog_button(ui, "Cancel", true, false).clicked();
                        let save = studio::dialog_button(ui, "Save", enabled, true).clicked();
                        (cancel, enabled && (save || submit))
                    })
                    .inner
                });
                if modal.inner.1 {
                    opt.name = draft.trim().to_owned();
                    room.username_draft = None;
                } else if modal.inner.0 || modal.should_close() {
                    room.username_draft = None;
                }
            }
            ui.add_space(12.);
            if !room.notice.is_empty() {
                ui.label(RichText::new(&room.notice).color(p.primary));
            }
            if room.join {
                let submit = code_input(ui, &mut room.input);
                ui.add_space(12.);
                if primary(
                    ui,
                    "Join room",
                    !connecting && invitation(&room.input).is_some(),
                ) || (!connecting && submit)
                {
                    room.connect(ui.ctx(), opt, false);
                }
            } else if primary(ui, "Create room", !connecting) {
                room.connect(ui.ctx(), opt, true);
            }
        });
        if connecting {
            ui.horizontal(|ui| {
                ui.spinner();
                if studio::dialog_button(ui, "Cancel", true, false).clicked() {
                    room.leave("");
                }
            });
        }
        ui.add_space(16.);
        egui::Frame::new()
            .inner_margin(8)
            .fill(p.container)
            .corner_radius(20)
            .show(ui, |ui| {
                if studio::nav(ui, "⚙", "Listen Together settings", false, false) {
                    room.settings = true;
                }
            });
    }
    fn room_card(&mut self, ui: &mut Ui) {
        let room = &mut self.room;

        let p = theme::palette(ui.ctx());
        if room.code.is_empty() {
            hero(ui);
        }
        if !room.notice.is_empty() {
            ui.horizontal_wrapped(|ui| {
                if room.connection.is_some() && room.code.is_empty() {
                    ui.spinner();
                }
                ui.label(RichText::new(&room.notice).color(p.primary));
            });
            ui.add_space(10.);
        }
        if room.retries > 0 {
            ui.spinner();
            if studio::dialog_button(ui, "Cancel", true, false).clicked() {
                room.leave("");
            }
            return;
        }
        if room.code.is_empty() {
            if studio::dialog_button(ui, "Cancel", true, false).clicked() {
                room.leave("");
            }
            return;
        }
        egui::Frame::new()
            .inner_margin(20)
            .corner_radius(28)
            .fill(p.container)
            .stroke(egui::Stroke::new(1_f32, p.outline_variant))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("Room code").size(12.).color(p.muted));
                    let code = format!("{} {}", &room.code[..4], &room.code[4..]);
                    ui.label(
                        RichText::new(code)
                            .monospace()
                            .size(32.)
                            .strong()
                            .color(p.primary),
                    );
                    ui.add_space(6.);
                    if ui
                        .add_sized(
                            [112., 48.],
                            egui::Button::new("Copy code")
                                .corner_radius(24)
                                .fill(egui::Color32::TRANSPARENT)
                                .stroke(egui::Stroke::new(1_f32, p.outline_variant)),
                        )
                        .clicked()
                    {
                        ui.ctx().copy_text(room.code.clone());
                        room.notice = "Code copied".into();
                    }
                    if studio::dialog_button(ui, "Copy invite link", true, false).clicked() {
                        ui.ctx()
                            .copy_text(format!("https://metrolist.cc/listen?code={}", room.code));
                        room.notice = "Link copied".into();
                    }
                });
            });
        if room.connection.is_none() {
            return;
        }
        ui.add_space(12.);
    }
    fn room_player(&mut self, ui: &mut Ui) {
        let room = &mut self.room;
        let p = theme::palette(ui.ctx());
        if let Some(track) = &self.current_track {
            let position = self
                .player
                .as_ref()
                .and_then(|player| player.number(c"time-pos"))
                .unwrap_or_default();
            let progress = track
                .duration_ms
                .filter(|duration| *duration > 0)
                .map_or(0., |duration| {
                    (position * 1000. / duration as f64).clamp(0., 1.) as f32
                });
            egui::Frame::new()
                .inner_margin(20)
                .corner_radius(28)
                .fill(p.container)
                .stroke(egui::Stroke::new(1_f32, p.outline_variant))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("Now playing").size(12.).color(p.muted));
                    ui.add(
                        egui::Label::new(RichText::new(&track.title).size(16.).strong()).truncate(),
                    );
                    ui.add(
                        egui::Label::new(RichText::new(&track.artist).color(p.muted)).truncate(),
                    );
                    ui.add_space(8.);
                    let (rail, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 6.),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect_filled(rail, 3, p.outline_variant);
                    if progress > 0. {
                        let fill = egui::Rect::from_min_size(
                            rail.min,
                            egui::vec2(rail.width() * progress, 6.),
                        );
                        ui.painter().rect_filled(fill, 3, p.primary);
                    }
                });
        }
        if room.guest() {
            ui.label("Playback follows the host. Use a song’s More menu to suggest a track.");
            if studio::dialog_button(ui, "Sync now", true, false).clicked() {
                room.respond("request_sync", "");
            }
        }
        if room.guest() && !room.remote.queue.is_empty() {
            studio::heading(ui, "Up next", 19.);
            for t in room.remote.queue.iter().take(50) {
                ui.add(egui::Label::new(format!("{} · {}", t.title, t.artist)).truncate());
            }
        }
        ui.add_space(12.);
        ui.vertical_centered(|ui| {
            let label = if room.hosting() {
                "End session"
            } else {
                "Leave room"
            };
            if ui
                .add_sized(
                    [200_f32.min(ui.available_width()), 56.],
                    egui::Button::new(RichText::new(label).size(16.).strong().color(p.text))
                        .corner_radius(28)
                        .fill(ui.visuals().error_fg_color.gamma_multiply(0.23)),
                )
                .clicked()
            {
                room.leave("");
            }
        });
    }
    fn room_people(&mut self, ui: &mut Ui) {
        let room = &mut self.room;
        let p = theme::palette(ui.ctx());
        let mut command = None;
        ui.horizontal(|ui| {
            studio::heading(ui, "Participants", 16.);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak(format!(
                    "{} connected",
                    room.members.iter().filter(|user| user.connected).count()
                ));
            });
        });
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(16, 12))
            .corner_radius(24)
            .fill(p.container)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::horizontal()
                    .id_salt("room-participants")
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 16.;
                        ui.horizontal(|ui| {
                            for user in &room.members {
                                ui.push_id(&user.id, |ui| {
                                    let is_host = user.id == room.host;
                                    let can_manage = room.hosting() && user.id != room.me;
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(80., 104.),
                                        egui::Layout::top_down(egui::Align::Center),
                                        |ui| {
                                            ui.set_width(80.);
                                            let (avatar, _) = ui.allocate_exact_size(
                                                egui::Vec2::splat(64.),
                                                egui::Sense::hover(),
                                            );
                                            let response = ui.interact(
                                                avatar,
                                                ui.id().with("avatar"),
                                                if can_manage {
                                                    egui::Sense::click()
                                                } else {
                                                    egui::Sense::hover()
                                                },
                                            );
                                            let bg = if user.connected {
                                                p.selected
                                            } else {
                                                p.highest
                                            };
                                            let fg = if user.connected {
                                                p.on_selected
                                            } else {
                                                p.muted
                                            };
                                            let hover = studio::motion(
                                                ui.ctx(),
                                                response.id,
                                                can_manage && response.hovered(),
                                                0.15,
                                            );
                                            ui.painter().circle_filled(avatar.center(), 32., bg);
                                            ui.painter().circle_filled(
                                                avatar.center(),
                                                32.,
                                                fg.gamma_multiply(hover * 0.12),
                                            );
                                            ui.painter().text(
                                                avatar.center(),
                                                egui::Align2::CENTER_CENTER,
                                                user.name
                                                    .chars()
                                                    .next()
                                                    .unwrap_or('?')
                                                    .to_uppercase()
                                                    .to_string(),
                                                egui::FontId::proportional(24.),
                                                fg,
                                            );
                                            if is_host {
                                                let center =
                                                    avatar.right_bottom() - egui::vec2(11., 11.);
                                                ui.painter().circle_filled(center, 12., p.primary);
                                                ui.painter().text(
                                                    center,
                                                    egui::Align2::CENTER_CENTER,
                                                    "★",
                                                    egui::FontId::proportional(14.),
                                                    p.on_primary,
                                                );
                                            }
                                            if can_manage {
                                                egui::Popup::menu(&response).show(|ui| {
                                                    for (label, key) in [
                                                        ("Make host", "transfer_host"),
                                                        ("Remove from room", "kick_user"),
                                                        ("Block user", "block"),
                                                    ] {
                                                        if ui.button(label).clicked() {
                                                            command = Some((key, user.id.clone()));
                                                            ui.close();
                                                        }
                                                    }
                                                });
                                                response.on_hover_cursor(
                                                    egui::CursorIcon::PointingHand,
                                                );
                                            }
                                            ui.add(egui::Label::new(&user.name).truncate());
                                            if !user.connected {
                                                ui.weak("Offline");
                                            } else if is_host {
                                                ui.weak("Host");
                                            }
                                        },
                                    );
                                });
                            }
                        });
                    });
            });
        if room.hosting() {
            if !room.requests.is_empty() {
                ui.add_space(12.);
                studio::heading(ui, "Join requests", 18.);
            }
            for req in &room.requests {
                if let Some(accepted) = pending_action(ui, &req.first, &req.second, None) {
                    let kind = if accepted {
                        "approve_join"
                    } else {
                        "reject_join"
                    };
                    command = Some((kind, req.first.clone()));
                }
            }
            if !room.suggestions.is_empty() {
                ui.add_space(12.);
                studio::heading(ui, "Song suggestions", 18.);
            }
            for req in &room.suggestions {
                if let Some(song) = &req.song
                    && let Some(accepted) =
                        pending_action(ui, &req.id, &song.title, Some(&song.artist))
                {
                    let kind = if accepted {
                        "approve_suggestion"
                    } else {
                        "reject_suggestion"
                    };
                    command = Some((kind, req.id.clone()));
                }
            }
        }
        if let Some((kind, id)) = command {
            if kind == "block" {
                if let Some(user) = room.members.iter().find(|u| u.id == id) {
                    self.preferences
                        .together
                        .blocked
                        .insert(user.name.trim().to_lowercase());
                }
                room.respond("kick_user", &id);
            } else {
                room.respond(kind, &id);
            }
            if kind.ends_with("_join") {
                room.requests.retain(|req| req.first != id);
            }
        }
    }
    fn room_settings_link(&mut self, ui: &mut Ui) {
        ui.add_space(12.);
        studio::settings_card(ui, 0, 1, |ui| {
            if studio::nav(ui, "⚙", "Listen Together settings", false, false) {
                self.room.settings = true;
            }
        });
    }
}

fn pending_action(ui: &mut Ui, id: &str, title: &str, subtitle: Option<&str>) -> Option<bool> {
    let p = theme::palette(ui.ctx());
    ui.push_id(id, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            let width = ui.available_width();
            let info_width = (width - 108.).max(0.);
            egui::Frame::new()
                .fill(p.container)
                .corner_radius(egui::CornerRadius {
                    nw: 24,
                    sw: 24,
                    ne: 4,
                    se: 4,
                })
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width((info_width - 24.).max(0.));
                    ui.horizontal(|ui| {
                        let (avatar, _) =
                            ui.allocate_exact_size(egui::Vec2::splat(40.), egui::Sense::hover());
                        ui.painter().circle_filled(avatar.center(), 20., p.selected);
                        let initial = if subtitle.is_some() {
                            "♫".into()
                        } else {
                            title
                                .chars()
                                .next()
                                .unwrap_or('?')
                                .to_uppercase()
                                .to_string()
                        };
                        ui.painter().text(
                            avatar.center(),
                            egui::Align2::CENTER_CENTER,
                            initial,
                            egui::FontId::proportional(16.),
                            p.on_selected,
                        );
                        ui.vertical(|ui| {
                            ui.add(egui::Label::new(RichText::new(title).size(16.)).truncate());
                            if let Some(subtitle) = subtitle {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(subtitle).size(12.).color(p.muted),
                                    )
                                    .truncate(),
                                );
                            }
                        });
                    });
                });
            let mut result = None;
            for (accept, label, fill, color) in [
                (true, "Approve", p.selected, p.on_selected),
                (false, "Decline", p.highest, p.text),
            ] {
                let radius = if accept {
                    egui::CornerRadius::same(4)
                } else {
                    egui::CornerRadius {
                        nw: 4,
                        sw: 4,
                        ne: 24,
                        se: 24,
                    }
                };
                let response = ui.add_sized(
                    [52., 56.],
                    egui::Button::new("").corner_radius(radius).fill(fill),
                );
                let center = response.rect.center();
                let stroke = egui::Stroke::new(2_f32, color);
                let draw_line = |from, to| {
                    ui.painter()
                        .line_segment([center + from, center + to], stroke);
                };
                if accept {
                    draw_line(egui::vec2(-7., 0.), egui::vec2(-2., 5.));
                    draw_line(egui::vec2(-2., 5.), egui::vec2(7., -5.));
                } else {
                    draw_line(egui::vec2(-5., -5.), egui::vec2(5., 5.));
                    draw_line(egui::vec2(5., -5.), egui::vec2(-5., 5.));
                }
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label)
                });
                if response.on_hover_text(label).clicked() {
                    result = Some(accept);
                }
            }
            result
        })
        .inner
    })
    .inner
}

fn primary(ui: &mut Ui, label: &str, enabled: bool) -> bool {
    let p = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 56.),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    let down = studio::motion(
        ui.ctx(),
        response.id.with("down"),
        response.is_pointer_button_down_on(),
        0.13,
    );
    let over = studio::motion(
        ui.ctx(),
        response.id.with("over"),
        enabled && (response.hovered() || response.has_focus()),
        0.18,
    );
    let bg = if enabled { p.primary } else { p.highest };
    let fg = if enabled { p.on_primary } else { p.muted };
    let rect = rect.shrink(2. * down);
    ui.painter().rect_filled(rect, 28, bg);
    ui.painter()
        .rect_filled(rect, 28, fg.gamma_multiply(over * 0.09));
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::new(15., studio::bold_family()),
        fg,
    );
    enabled
        && response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
}

fn tabs(ui: &mut Ui, join: &mut bool) {
    ui.spacing_mut().item_spacing.x = 8.;
    hero(ui);
    let p = theme::palette(ui.ctx());
    let (area, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 60.), egui::Sense::hover());
    ui.painter().rect_filled(area, 30, p.container);
    let width = (area.width() - 12.) / 2.;
    let center = |i: f32| area.left_center() + egui::vec2(4. + width * 0.5 + i * (width + 4.), 0.);
    for (i, label) in ["Host", "Join"].iter().enumerate() {
        let rect = egui::Rect::from_center_size(center(i as f32), egui::vec2(width, 52.));
        let response = ui.interact(rect, ui.id().with(label), egui::Sense::click());
        let selected = *join == (i == 1);
        let tint = studio::motion(ui.ctx(), response.id.with("selected"), selected, 0.18);
        let press = studio::motion(
            ui.ctx(),
            response.id.with("pressed"),
            response.is_pointer_button_down_on(),
            0.12,
        );
        let corner = (26. - 8. * press).round() as u8;
        ui.painter()
            .rect_filled(rect, corner, p.primary.gamma_multiply(tint));
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                true,
                *join == (i == 1),
                *label,
            )
        });
        if response.hovered() || response.has_focus() {
            ui.painter()
                .rect_filled(rect, 26, p.text.gamma_multiply(0.06));
        }
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::new(16., studio::bold_family()),
            if selected { p.on_primary } else { p.muted },
        );
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            *join = i == 1;
        }
    }
}

fn code_input(ui: &mut Ui, code: &mut String) -> bool {
    let p = theme::palette(ui.ctx());
    ui.label(RichText::new("Room code").strong());
    let available = ui.available_width();
    let gap = if available < 320. { 4. } else { 8. };
    let width = ((available - 7. * gap) / 8.).max(1.);
    let (bounds, _) = ui.allocate_exact_size(
        egui::vec2(available, if available < 320. { 48. } else { 60. }),
        egui::Sense::hover(),
    );
    let id = egui::Id::new("room-code");
    let mut editor = ui.new_child(egui::UiBuilder::new().max_rect(bounds));
    editor.set_opacity(0.);
    let response = editor.put(
        bounds,
        TextEdit::singleline(code)
            .id(id)
            .char_limit(256)
            .frame(false)
            .desired_width(available),
    );
    if response.changed() {
        *code = invitation(code).unwrap_or_else(|| {
            if code.contains("://") {
                return String::new();
            }
            code.chars()
                .filter(char::is_ascii_alphanumeric)
                .take(8)
                .map(|c| c.to_ascii_uppercase())
                .collect()
        });
    }
    let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    if response.clicked() {
        let cursor = egui::text::CCursor::new(code.len());
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(cursor)));
        state.store(ui.ctx(), id);
    }
    for i in 0..8 {
        let rect = egui::Rect::from_min_size(
            bounds.min + egui::vec2((width + gap) * i as f32, 0.),
            egui::vec2(width, bounds.height()),
        );
        let active = response.has_focus() && i == code.len().min(7);
        let amount = studio::motion(ui.ctx(), id.with(i), active, 0.16);
        ui.painter().rect(
            rect,
            14,
            p.container,
            egui::Stroke::new(
                1_f32 + amount,
                if i < code.len() || active {
                    p.primary
                } else {
                    p.outline_variant
                },
            ),
            egui::StrokeKind::Inside,
        );
        if let Some(c) = code.as_bytes().get(i) {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                *c as char,
                egui::FontId::new(22., studio::bold_family()),
                p.text,
            );
        }
    }
    response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}
