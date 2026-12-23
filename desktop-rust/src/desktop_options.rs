use super::{Desktop, Page, studio};
use eframe::egui::{self, Key, Modifiers, Ui};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    mode: Mode,
    pub font: Option<String>,
    stage: bool,
    pub hero: bool,
    pub compact_transport: bool,
    pub matugen: bool,
    pub history: bool,
    pub animations: bool,
    pub scale: f64,
    seek_seconds: f64,
    pub speed: f64,
    pub offset_ms: f64,
    pub text_size: f64,
    pub spacing: f64,
    pub alignment: egui::Align,
    pub word_sync: bool,
    pub auto_scroll: bool,
    pub click_seek: bool,
    pub neutral: bool,
    pub subtitles: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            mode: Mode::System,
            font: None,
            stage: false,
            hero: false,
            compact_transport: false,
            matugen: false,
            history: true,
            animations: true,
            scale: 100.,
            seek_seconds: 10.,
            speed: 100.,
            offset_ms: 0.,
            text_size: 36.,
            spacing: 130.,
            alignment: egui::Align::Center,
            word_sync: true,
            auto_scroll: true,
            click_seek: true,
            neutral: false,
            subtitles: false,
        }
    }
}
impl Options {
    pub fn dark(&self, ctx: &egui::Context) -> bool {
        match self.mode {
            Mode::Light => false,
            Mode::Dark => true,
            Mode::System => ctx.system_theme() != Some(egui::Theme::Light),
        }
    }
}

fn toggle(ui: &mut Ui, title: &str, checked: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(title);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            studio::switch(ui, title, checked)
        });
    });
}
impl Desktop {
    pub fn display_settings(&mut self, ui: &mut Ui) {
        let opts = &mut self.preferences.desktop;
        studio::eyebrow(ui, "DISPLAY");
        studio::settings_card(ui, 0, 3, |ui| {
            studio::heading(ui, "App layout", 16.);
            ui.horizontal_wrapped(|ui| {
                for (name, stage) in [("Canvas", false), ("Stage", true)] {
                    if studio::settings_chip(ui, name, opts.stage == stage) {
                        opts.stage = stage;
                    }
                }
            });
            ui.add_space(8.);
            toggle(ui, "Show featured player on Home", &mut opts.hero);
            toggle(ui, "Compact player controls", &mut opts.compact_transport);
            toggle(ui, "Matugen colors", &mut opts.matugen);
            studio::heading(ui, "Theme", 16.);
            ui.horizontal_wrapped(|ui| {
                for (name, mode) in [
                    ("System", Mode::System),
                    ("Light", Mode::Light),
                    ("Dark", Mode::Dark),
                ] {
                    if studio::settings_chip(ui, name, opts.mode == mode) {
                        opts.mode = mode;
                    }
                }
            });
        });
        studio::settings_card(ui, 1, 3, |ui| {
            toggle(ui, "Animations", &mut opts.animations)
        });
        studio::settings_card(ui, 2, 3, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Interface scale");
                for scale in [80, 90, 100, 110, 125, 150] {
                    if studio::settings_chip(ui, &format!("{scale}%"), opts.scale == scale as f64) {
                        opts.scale = scale as f64;
                        ui.ctx().set_zoom_factor(scale as f32 / 100.);
                    }
                }
            });
        });
        ui.add_space(16.);
    }
    pub fn font_settings(&mut self, ui: &mut Ui) {
        studio::settings_card(ui, 0, 1, |ui| {
            self.font_picker
                .settings(ui, &mut self.preferences.desktop.font)
        });
        ui.add_space(16.);
    }
    pub fn lyric_settings(&mut self, ui: &mut Ui) {
        let opts = &mut self.preferences.desktop;
        studio::eyebrow(ui, "LYRICS");
        studio::settings_card(ui, 0, 3, |ui| {
            let palette = super::theme::palette(ui.ctx());
            egui::Frame::new()
                .fill(palette.low)
                .inner_margin(16)
                .corner_radius(16)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let highlight = if opts.neutral {
                        palette.text
                    } else {
                        palette.primary
                    };
                    super::lyrics::text_row(ui, "Previous line", opts, palette.muted);
                    super::lyrics::text_row(ui, "Current line", opts, highlight);
                    super::lyrics::text_row(ui, "Next line", opts, palette.muted);
                });
            ui.add_space(12.);
            ui.horizontal_wrapped(|ui| {
                ui.label("Text alignment");
                for (label, align) in [
                    ("Left", egui::Align::LEFT),
                    ("Center", egui::Align::Center),
                    ("Right", egui::Align::RIGHT),
                ] {
                    if studio::settings_chip(ui, label, opts.alignment == align) {
                        opts.alignment = align;
                    }
                }
            });
            studio::settings_slider(ui, "Text size", &mut opts.text_size, 16., 60., " px");
            studio::settings_slider(ui, "Line spacing", &mut opts.spacing, 100., 200., "%");
        });
        studio::settings_card(ui, 1, 3, |ui| {
            toggle(ui, "Word-by-word highlighting", &mut opts.word_sync);
            toggle(ui, "Neutral lyric color", &mut opts.neutral);
            toggle(ui, "Click lyrics to seek", &mut opts.click_seek);
            toggle(ui, "Show subtitles during playback", &mut opts.subtitles);
            toggle(ui, "Auto-scroll lyrics", &mut opts.auto_scroll);
        });
        studio::settings_card(ui, 2, 3, |ui| {
            studio::settings_slider(
                ui,
                "Global lyrics offset",
                &mut opts.offset_ms,
                -5000.,
                5000.,
                " ms",
            );
            if ui.button("Reset offset").clicked() {
                opts.offset_ms = 0.;
            }
        });
        ui.add_space(16.);
    }
    pub fn playback_settings(&mut self, ui: &mut Ui) {
        let opts = &mut self.preferences.desktop;
        studio::settings_card(ui, 0, 2, |ui| {
            studio::settings_slider(ui, "Seek duration", &mut opts.seek_seconds, 5., 30., " s");
            let changed =
                studio::settings_slider(ui, "Playback speed", &mut opts.speed, 50., 200., "%");
            let reset = ui.button("Reset speed").clicked();
            if reset {
                opts.speed = 100.;
            }
            if (changed || reset)
                && let Some(player) = &self.player
                && let Err(error) =
                    player.command(&["set", "speed", &(opts.speed / 100.).to_string()])
            {
                self.playback_status = error;
            }
        });
        studio::settings_card(ui, 1, 2, |ui| {
            toggle(ui, "Save listening history", &mut opts.history);
            studio::heading(ui, "Sleep timer", 16.);
            ui.horizontal_wrapped(|ui| {
                for minutes in [15, 30, 45, 60, 90] {
                    if studio::settings_chip(ui, &format!("{minutes} min"), false) {
                        self.sleep_deadline =
                            Some(Instant::now() + Duration::from_secs(minutes * 60));
                    }
                }
                if let Some(end) = self.sleep_deadline {
                    ui.label(super::format_time(
                        end.saturating_duration_since(Instant::now()).as_secs_f64(),
                    ));
                    if ui.button("Cancel").clicked() {
                        self.sleep_deadline = None;
                    }
                }
            });
            if ui.button("Keyboard shortcuts").clicked() {
                self.shortcuts_open = true;
            }
        });
        ui.add_space(16.);
    }
    pub fn update_desktop_options(&mut self, ctx: &egui::Context) {
        let enabled = self.preferences.desktop.animations;
        if (ctx.style().animation_time > 0.) != enabled {
            ctx.style_mut(|style| style.animation_time = if enabled { 0.2 } else { 0. });
        }
        if let Some(end) = self.sleep_deadline {
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.sleep_deadline = None;
                if let Some(player) = &self.player
                    && let Err(error) = player.command(&["set", "pause", "yes"])
                {
                    self.playback_status = error;
                }
            } else {
                ctx.request_repaint_after(if self.page == Page::Settings {
                    remaining.min(Duration::from_secs(1))
                } else {
                    remaining
                });
            }
        }
        if self.shortcuts_open {
            let dialog = egui::Modal::new(egui::Id::new("shortcuts"))
                .frame(
                    egui::Frame::new()
                        .inner_margin(22)
                        .corner_radius(24)
                        .fill(super::theme::palette(ctx).container),
                )
                .show(ctx, |ui| {
                    ui.set_width(430_f32.min(ctx.screen_rect().width() - 64.));
                    studio::heading(ui, "Keyboard shortcuts", 22.);
                    ui.add_space(12.);
                    egui::ScrollArea::vertical()
                        .max_height(ctx.screen_rect().height() * 0.69)
                        .show(ui, |ui| {
                            egui::Grid::new("shortcut-keys")
                                .spacing([22., 10.])
                                .show(ui, |ui| {
                                    for (keys, label) in [
                                        ("Space", "Play / pause"),
                                        ("Left / Right", "Seek backward / forward"),
                                        ("Ctrl + Left / Right", "Previous / next"),
                                        ("0–9", "Seek to 0–90%"),
                                        ("Up / Down", "Volume"),
                                        ("M", "Mute"),
                                        ("S", "Shuffle"),
                                        ("R", "Repeat"),
                                        ("L", "Lyrics"),
                                        ("C", "Subtitles"),
                                        ("Q", "Queue"),
                                        ("F", "Fullscreen"),
                                        ("Ctrl + K / Ctrl + F", "Search"),
                                        ("Ctrl + ,", "Settings"),
                                        ("Ctrl + /", "Keyboard shortcuts"),
                                        ("F5", "Refresh"),
                                    ] {
                                        ui.strong(keys);
                                        ui.label(label);
                                        ui.end_row();
                                    }
                                });
                        });
                    ui.add_space(10.);
                    studio::dialog_button(ui, "Close", true, true).clicked()
                });
            if dialog.inner || dialog.should_close() {
                self.shortcuts_open = false;
            }
        }
    }
    pub fn desktop_keys(&mut self, ctx: &egui::Context) {
        let modifiers = ctx.input(|i| i.modifiers);
        if modifiers.alt || modifiers.shift {
            return;
        }
        let key = |k| ctx.input_mut(|i| i.consume_key(modifiers, k));
        if modifiers.command {
            if key(Key::Comma) {
                self.navigate(ctx, Page::Settings);
            } else if key(Key::Slash) || key(Key::Backtick) {
                self.shortcuts_open = true;
            } else if key(Key::ArrowRight) && self.can_play_next() {
                self.play_next();
            } else if key(Key::ArrowLeft) {
                self.play_previous();
            }
            return;
        }
        if modifiers != Modifiers::NONE {
            return;
        }
        if key(Key::F5) {
            self.load(ctx, self.page.clone());
        }
        if key(Key::F) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(
                !ctx.input(|i| i.viewport().fullscreen.unwrap_or_default()),
            ));
        }
        if key(Key::Q) {
            self.queue_open = !self.queue_open;
        }
        if key(Key::Slash) {
            self.lyrics_activity = None;
            ctx.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e,egui::Event::Text(t) if t=="/"))
            });
            ctx.memory_mut(|m| m.request_focus(egui::Id::new("global-search")));
        }
        if self.current.is_none() {
            return;
        }
        if key(Key::C) {
            self.preferences.desktop.subtitles = !self.preferences.desktop.subtitles;
        }
        if key(Key::L) {
            self.lyrics_activity = self.lyrics_activity.is_none().then(Instant::now);
        }
        if key(Key::R) {
            self.preferences.repeat = self.preferences.repeat.next();
        }
        if key(Key::S) && !self.search_playback {
            self.preferences.shuffle = !self.preferences.shuffle;
        }
        let Some(player) = &self.player else {
            return;
        };
        let delta = if key(Key::ArrowUp) {
            10.
        } else if key(Key::ArrowDown) {
            -10.
        } else {
            0.
        };
        let mute = key(Key::M);
        if delta != 0. || mute {
            self.preferences.volume = (self.preferences.volume + delta).clamp(0., 100.);
            self.preferences.muted = mute && !self.preferences.muted;
            if let Err(error) = player
                .command(&["set", "volume", &self.preferences.volume.to_string()])
                .and_then(|_| {
                    player.command(&[
                        "set",
                        "mute",
                        if self.preferences.muted { "yes" } else { "no" },
                    ])
                })
            {
                self.playback_status = error;
            }
        }
        let duration = player.number(c"duration").unwrap_or_default();
        if duration <= 0. {
            return;
        }
        let step = self.preferences.desktop.seek_seconds;
        let direction = if key(Key::ArrowRight) {
            1.
        } else if key(Key::ArrowLeft) {
            -1.
        } else {
            0.
        };
        if direction != 0. {
            if let Some(pos) = player.number(c"time-pos") {
                self.seek((pos + direction * step).clamp(0., duration));
            }
        } else if let Some(n) = [
            Key::Num0,
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
            Key::Num8,
            Key::Num9,
        ]
        .into_iter()
        .position(key)
        {
            self.seek(duration * n as f64 / 10.);
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Listen {
    pub track: super::Track,
    at: u64,
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
impl Listen {
    pub fn new(track: super::Track) -> Self {
        Self {
            track,
            at: now_seconds(),
        }
    }
}

impl Desktop {
    pub fn listening_summary(&mut self, ui: &mut Ui) -> Vec<super::Track> {
        let id = ui.id().with("history-period");
        let mut days = ui.data(|data| data.get_temp::<u64>(id)).unwrap_or(0);
        ui.horizontal_wrapped(|ui| {
            for (label, period) in [
                ("All time", 0),
                ("7 days", 7),
                ("30 days", 30),
                ("90 days", 90),
            ] {
                if studio::settings_chip(ui, label, days == period) {
                    days = period;
                    ui.data_mut(|data| data.insert_temp(id, days));
                }
            }
        });
        let cutoff = if days == 0 {
            0
        } else {
            now_seconds().saturating_sub(days * 86400)
        };
        let entries = self
            .preferences
            .listens
            .iter()
            .filter(|entry| entry.at >= cutoff);
        ui.add_space(12.);
        if self.page == Page::History {
            return entries.map(|entry| entry.track.clone()).collect();
        }
        let mut tracks = std::collections::HashMap::new();
        let mut artists = std::collections::HashMap::new();
        let mut count = 0;
        for entry in entries {
            count += 1;
            let track = &entry.track;
            tracks.entry(&track.id).or_insert((0usize, track)).0 += 1;
            if !track.artist.is_empty() {
                *artists.entry(&track.artist).or_insert(0usize) += 1;
            }
        }
        if count == 0 {
            return Vec::new();
        }
        studio::settings_card(ui, 0, 1, |ui| {
            studio::heading(
                ui,
                format!(
                    "{count} plays  ·  {} songs  ·  {} artists",
                    tracks.len(),
                    artists.len()
                ),
                18.,
            );
            if let Some((artist, plays)) = artists.into_iter().max_by_key(|(name, n)| (*n, *name)) {
                ui.label(format!("Top artist  ·  {artist}  ·  {plays} plays"));
            }
        });
        ui.add_space(12.);
        studio::eyebrow(ui, "MOST PLAYED");
        let mut ranked: Vec<_> = tracks.into_values().collect();
        ranked.sort_by_key(|(n, t)| (std::cmp::Reverse(*n), &t.title, &t.id));
        ranked.into_iter().map(|(_, track)| track.clone()).collect()
    }

    pub fn stage_enabled(&self, ctx: &egui::Context) -> bool {
        self.preferences.desktop.stage
            && self.current.is_some()
            && ctx.screen_rect().width() >= 1040.
            && self.playback_status.is_empty()
    }

    pub fn stage_controls(&mut self, ui: &mut Ui) {
        let palette = super::theme::palette(ui.ctx());
        let playing =
            self.active && self.player.as_ref().and_then(|p| p.flag(c"pause")) == Some(false);
        if playing {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        ui.spacing_mut().item_spacing.x = 4.;
        if studio::transport_icon(
            ui,
            "previous",
            "Previous",
            34.,
            self.active || !self.played.is_empty(),
            false,
            false,
        ) {
            self.play_previous();
        }
        if studio::play_button(ui, palette, 38., playing, true, false) {
            self.toggle_playback();
        }
        if studio::transport_icon(
            ui,
            "next",
            &self.next_track_label(),
            34.,
            self.can_play_next(),
            false,
            false,
        ) {
            self.play_next();
        }
        let mut pos = self
            .player
            .as_ref()
            .and_then(|p| p.number(c"time-pos"))
            .unwrap_or_default();
        let duration = self
            .player
            .as_ref()
            .and_then(|p| p.number(c"duration"))
            .unwrap_or_default();
        if ui.available_width() >= 490. {
            let (cover, response) =
                ui.allocate_exact_size(egui::Vec2::splat(36.), egui::Sense::click());
            let url = self
                .current_track
                .as_ref()
                .and_then(|track| track.cover_url());
            if let Some(texture) = self.thumbnails.thumbnail(ui, cover, url.as_deref()) {
                studio::rounded_artwork(ui, cover, texture, 6);
            } else {
                ui.painter().rect_filled(cover, 6, palette.high);
                studio::icon(ui.painter(), cover.center(), "♫", palette.primary);
            }
            if response.on_hover_text("Expand player").clicked() {
                self.expand_player();
            }
        }
        let width = (ui.available_width() - 290.).clamp(140., 360.);
        let title = self.current.as_deref().unwrap_or_default();
        let artist = self
            .current_track
            .as_ref()
            .map_or("", |t| t.artist.as_str());
        let mut seek = false;
        ui.allocate_ui_with_layout(
            egui::vec2(width, 44.),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(if artist.is_empty() {
                            title.to_owned()
                        } else {
                            format!("{title}  ·  {artist}")
                        })
                        .strong(),
                    )
                    .truncate(),
                )
                .on_hover_text(format!(
                    "{} / {}",
                    super::format_time(pos),
                    super::format_time(duration)
                ));
                seek = studio::transport_slider(
                    ui,
                    "Playback position",
                    &mut pos,
                    duration,
                    width,
                    true,
                );
            },
        );
        if seek {
            self.seek(pos);
        }
        if studio::transport_icon(
            ui,
            "lyrics",
            "Lyrics",
            32.,
            true,
            self.lyrics_activity.is_some(),
            false,
        ) {
            self.lyrics_activity = self.lyrics_activity.is_none().then(Instant::now);
        }
        if studio::transport_icon(ui, "≡", "Queue", 32., true, self.queue_open, false) {
            self.queue_open = !self.queue_open;
        }
        if studio::transport_icon(
            ui,
            "mini-player",
            "Floating music player",
            32.,
            true,
            self.preferences.floating_player,
            false,
        ) {
            self.preferences.floating_player = !self.preferences.floating_player;
        }
        if studio::transport_slider(ui, "Volume", &mut self.preferences.volume, 100., 74., false)
            && let Some(player) = &self.player
            && let Err(error) =
                player.command(&["set", "volume", &self.preferences.volume.to_string()])
        {
            self.playback_status = error;
        }
    }
}

impl Desktop {
    pub fn subtitle_overlay(&self, ctx: &egui::Context) {
        let Some(Ok(super::lyrics::Lyrics::Synced(lines))) = &self.lyrics else {
            return;
        };
        let Some(pos) = self.player.as_ref().and_then(|p| p.number(c"time-pos")) else {
            return;
        };
        let time = pos + self.lyrics_offset + self.preferences.desktop.offset_ms / 1000.;
        let Some(index) = super::lyrics::active_line(lines, time) else {
            return;
        };
        let text = &lines[index].text;
        if text.trim().is_empty() {
            return;
        }
        let region = ctx.available_rect();
        egui::Area::new(egui::Id::new("subtitles"))
            .order(egui::Order::Middle)
            .interactable(false)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(region.center_bottom() - egui::vec2(0., 16.))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(egui::Color32::from_black_alpha(208))
                    .corner_radius(14)
                    .inner_margin(egui::Margin::symmetric(18, 10))
                    .show(ui, |ui| {
                        ui.set_max_width((region.width() - 56.).clamp(120., 760.));
                        ui.label(
                            egui::RichText::new(text)
                                .family(studio::bold_family())
                                .size(21.)
                                .color(egui::Color32::WHITE),
                        );
                    });
            });
    }
}

#[test]
fn older_desktop_settings_keep_user_choices_and_fill_new_defaults() {
    let options: Options = serde_json::from_str(r#"{"stage":true,"animations":false}"#).unwrap();
    assert!(options.stage && !options.animations);
    assert_eq!(options.scale, 100.);
    assert!(options.font.is_none());
    assert!(options.auto_scroll && options.click_seek);
}
