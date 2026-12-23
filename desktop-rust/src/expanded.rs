use crate::{Desktop, Repeat, format_time, studio, theme};
use eframe::egui::{self, RichText, Ui};
use std::time::{Duration, Instant};

impl Desktop {
    pub fn expand_player(&mut self) {
        self.lyrics_activity = None;
        self.queue_open = false;
        self.expanded = self.current.is_some();
    }

    pub fn expanded_player(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui.ctx());
        let playing = self.active
            && self
                .player
                .as_ref()
                .and_then(|player| player.flag(c"pause"))
                == Some(false);
        if playing {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        let mut position = self
            .player
            .as_ref()
            .and_then(|player| player.number(c"time-pos"))
            .unwrap_or(0.);
        let duration = self
            .player
            .as_ref()
            .and_then(|player| player.number(c"duration"))
            .unwrap_or(0.);
        let track = self.current_track.clone();
        let art = track.as_ref().and_then(|track| track.artwork.as_deref());
        let bounds = ui.max_rect().shrink(14.);
        let width = bounds.width().clamp(1., 640.);
        let side = (width * 0.84).min((bounds.height() - 330.0).max(104.0));
        if studio::header_button(ui, "←", "Back", true, false) {
            self.expanded = false;
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.set_width(width);
                    ui.add_space(if bounds.height() > 720.0 { 30.0 } else { 8.0 });
                    let (cover, response) =
                        ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::click());
                    if let Some(texture) = self.album_art.texture_for(art) {
                        studio::rounded_artwork(ui, cover, texture, 22);
                    } else {
                        ui.painter().rect_filled(cover, 22, p.selected);
                        studio::icon(ui.painter(), cover.center(), "♫", p.on_selected);
                    }
                    if response.on_hover_text("Collapse player").clicked() {
                        self.expanded = false;
                    }
                    ui.add_space(if bounds.height() > 720.0 { 48.0 } else { 16.0 });
                    ui.horizontal(|ui| {
                        let room = ui.available_width() - 92.;
                        ui.allocate_ui_with_layout(
                            egui::vec2(room.max(1.), 50.),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                ui.set_width(room.max(1.));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(self.current.as_deref().unwrap_or_default())
                                            .font(egui::FontId::new(21., studio::bold_family())),
                                    )
                                    .truncate(),
                                );
                                let detail = if self.playback_status.is_empty() {
                                    track.as_ref().map_or("", |t| t.artist.as_str())
                                } else {
                                    &self.playback_status
                                };
                                ui.add(
                                    egui::Label::new(RichText::new(detail).color(p.muted))
                                        .truncate(),
                                );
                            },
                        );
                        if let Some(track) = &track {
                            let liked = self.preferences.liked.iter().any(|t| t.id == track.id);
                            if studio::transport_icon(
                                ui,
                                if liked { "♥" } else { "heart-outline" },
                                "Liked Songs",
                                36.,
                                true,
                                liked,
                                false,
                            ) {
                                self.toggle_liked(track.clone());
                            }
                        }
                        if studio::transport_icon(ui, "queue", "Queue", 36., true, false, false) {
                            self.queue_open = true;
                            self.expanded = false;
                        }
                    });
                    if studio::transport_slider(
                        ui,
                        "Playback position",
                        &mut position,
                        duration,
                        width,
                        true,
                    ) {
                        self.seek(position);
                    }
                    ui.horizontal(|ui| {
                        ui.small(format_time(position));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.small(format_time(duration));
                        });
                    });
                    ui.horizontal(|ui| {
                        ui.add_space(((ui.available_width() - 284.) / 2.).max(0.));
                        if studio::expressive_skip_button(
                            ui,
                            "SkipPrevious",
                            &self.previous_track_label(),
                            52.0,
                            self.active || !self.played.is_empty(),
                        ) {
                            self.play_previous();
                        }
                        if studio::expressive_play_button(ui, p, playing, 168.0, 62.0) {
                            self.toggle_playback();
                        }
                        if studio::expressive_skip_button(
                            ui,
                            "SkipNext",
                            &self.next_track_label(),
                            52.0,
                            self.can_play_next(),
                        ) {
                            self.play_next();
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        if studio::transport_icon(ui, "lyrics", "Lyrics", 34., true, false, false) {
                            self.lyrics_activity = Some(Instant::now());
                            self.expanded = false;
                        }
                        if studio::transport_icon(
                            ui,
                            "shuffle",
                            "Shuffle",
                            34.,
                            !self.search_playback,
                            self.preferences.shuffle && !self.search_playback,
                            false,
                        ) {
                            self.preferences.shuffle = !self.preferences.shuffle;
                        }
                        if studio::transport_icon(
                            ui,
                            if self.preferences.repeat == Repeat::One {
                                "repeat-one"
                            } else {
                                "repeat"
                            },
                            self.preferences.repeat.label(),
                            34.,
                            true,
                            self.preferences.repeat != Repeat::Off,
                            false,
                        ) {
                            self.preferences.repeat = self.preferences.repeat.next();
                        }
                        ui.add_space((ui.available_size_before_wrap().x - 178.).max(0.));
                        if studio::transport_icon(
                            ui,
                            "mini-player",
                            "Floating music player",
                            34.,
                            true,
                            self.preferences.floating_player,
                            false,
                        ) {
                            self.preferences.floating_player = !self.preferences.floating_player;
                        }
                        if studio::transport_slider(
                            ui,
                            "Volume",
                            &mut self.preferences.volume,
                            100.,
                            78.,
                            false,
                        ) && let Some(player) = &self.player
                            && let Err(err) = player.command(&[
                                "set",
                                "volume",
                                &self.preferences.volume.to_string(),
                            ])
                        {
                            self.playback_status = err;
                        }
                        ui.small(format!("{:.0}%", self.preferences.volume));
                    });
                });
            });
    }
}
