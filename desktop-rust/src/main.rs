#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod account;
mod cache;
mod catalog;
mod library;
mod lyrics;
mod player;
mod studio;
mod theme;
mod visualizer;
mod wallpaper_lyrics;

use catalog::{Category, Item, Section, Track};
use eframe::egui::{self, RichText};
use player::{PlaybackEvent, Player};
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};

type LyricsResult = Result<lyrics::Lyrics, lyrics::LookupError>;

enum CatalogContent {
    Home(Vec<Track>, Vec<Section>),
    Tracks(Vec<Track>),
    Sections(Vec<Section>),
}

#[derive(Clone, PartialEq, Eq)]
enum Page {
    Home,
    Search(String),
    Liked,
    Local,
    Downloads,
    Cached,
    LocalPlaylist(String),
    Settings,
    Playlist {
        id: String,
        title: String,
    },
    Browse {
        category: Category,
        id: String,
        title: String,
    },
}

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
enum Repeat {
    #[default]
    Off,
    All,
    One,
}
impl Repeat {
    fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Off => "Repeat off",
            Self::All => "Repeat all",
            Self::One => "Repeat one",
        }
    }
}

struct LyricsLookup {
    duration: Option<f64>,
    artist: String,
    album: Option<String>,
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(default)]
struct Preferences {
    liked: Vec<Track>,
    recent_searches: Vec<Track>,
    local_playlists: Vec<library::Playlist>,
    downloads: Vec<library::Download>,
    imported_kotlin: bool,
    local_files: Vec<PathBuf>,
    floating_player: bool,
    visualizer: visualizer::Settings,
    wallpaper_lyrics: wallpaper_lyrics::Settings,
    volume: f64,
    muted: bool,
    cache_limit_mib: u16,
    collapsed_library: bool,
    shuffle: bool,
    repeat: Repeat,
    show_now_playing: bool,
    pure_black: bool,
    dynamic_color: bool,
    fallback_color: u32,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            liked: Vec::new(),
            recent_searches: Vec::new(),
            local_playlists: Vec::new(),
            downloads: Vec::new(),
            imported_kotlin: false,
            local_files: Vec::new(),
            floating_player: false,
            visualizer: visualizer::Settings::default(),
            wallpaper_lyrics: wallpaper_lyrics::Settings::default(),
            volume: 75.0,
            muted: false,
            cache_limit_mib: cache::DEFAULT_LIMIT_MIB,
            collapsed_library: false,
            shuffle: false,
            repeat: Repeat::Off,
            show_now_playing: false,
            pure_black: true,
            dynamic_color: true,
            fallback_color: theme::DEFAULT_SEED,
        }
    }
}

struct PlaylistEditor {
    id: Option<String>,
    name: String,
    request_focus: bool,
}

enum TrackAction {
    AddToPlaylist(Track),
    Download(Track),
    RemoveFromPlaylist(String, String),
}

struct Desktop {
    agent: ureq::Agent,
    query: String,
    page: Page,
    history: Vec<Page>,
    forward: Vec<Page>,
    queue_open: bool,
    search_due: Option<Instant>,
    artwork: studio::Artwork,
    album_art: studio::Artwork,
    theme: theme::AnimatedPalette,
    visualizer: visualizer::Visualizer,
    wallpaper_lyrics: wallpaper_lyrics::Widget,
    #[cfg(target_os = "linux")]
    wallpaper_lyrics_import: Option<String>,
    #[cfg(target_os = "linux")]
    visualizer_import: Option<String>,
    thumbnails: studio::ArtworkCache,
    account: Option<Arc<account::Account>>,
    login: Option<Receiver<Result<account::Account, String>>>,
    login_error: Option<String>,
    imported_cache: Vec<library::Download>,
    native_cache: Vec<library::Download>,
    cache_job: Option<Receiver<()>>,
    cache_attempted: bool,
    playback_started: Option<Instant>,
    results: Result<Vec<Track>, String>,
    sections: Vec<Section>,
    search_category: Option<Category>,
    filtered_results: Option<Result<Vec<Section>, String>>,
    filter_request: Option<Receiver<Result<Vec<Section>, String>>>,
    supplemental_songs: Option<Receiver<Result<Vec<Section>, String>>>,
    pending: Option<Receiver<Result<CatalogContent, String>>>,
    player: Option<Player>,
    playback_context: egui::Context,
    media_controls: Option<MediaControls>,
    media_events: Receiver<MediaControlEvent>,
    published_media_title: Option<String>,
    published_media_state: Option<bool>,
    current: Option<String>,
    playback_source: Option<String>,
    current_track: Option<Track>,
    lyrics: Option<LyricsResult>,
    lyrics_pending: Option<(String, Receiver<LyricsResult>)>,
    lyrics_activity: Option<Instant>,
    lyrics_offset: f64,
    lyrics_lookup: Option<LyricsLookup>,
    playback_status: String,
    active: bool,
    local_path: String,
    playlist_editor: Option<PlaylistEditor>,
    playlist_picker: Option<(Track, String)>,
    playlist_delete: Option<(String, String)>,
    download_queue: VecDeque<Track>,
    download_job: Option<Receiver<Result<library::Download, String>>>,
    library_status: Option<String>,
    preferences: Preferences,
    queue: VecDeque<Track>,
    played: Vec<Track>,
}

impl Desktop {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = &cc.egui_ctx;
        let (media_send, media_events) = mpsc::channel();
        let media_ctx = ctx.clone();
        #[cfg(windows)]
        let hwnd = {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            cc.window_handle()
                .ok()
                .and_then(|handle| match handle.as_raw() {
                    RawWindowHandle::Win32(handle) => {
                        Some(handle.hwnd.get() as *mut std::ffi::c_void)
                    }
                    _ => None,
                })
        };
        #[cfg(not(windows))]
        let hwnd = None;
        let media_controls = MediaControls::new(souvlaki::PlatformConfig {
            display_name: "Metrolist",
            dbus_name: "MetrolistRust",
            hwnd,
        })
        .ok()
        .and_then(|mut controls| {
            controls
                .attach(move |event| {
                    if media_send.send(event).is_ok() {
                        media_ctx.request_repaint();
                    }
                })
                .ok()?;
            Some(controls)
        });
        let mut preferences: Preferences = cc
            .storage
            .and_then(|storage| eframe::get_value(storage, "preferences"))
            .unwrap_or_default();
        preferences
            .liked
            .retain(|track| catalog::valid_id(&track.id));
        preferences.volume = if preferences.volume.is_finite() {
            preferences.volume.clamp(0.0, 100.0)
        } else {
            75.0
        };
        if !preferences.imported_kotlin {
            let (playlists, downloads) = library::import_kotlin();
            preferences.local_playlists.extend(playlists);
            preferences.downloads.extend(downloads);
            preferences.imported_kotlin = true;
        }
        preferences
            .downloads
            .retain(|download| download.path.is_file());
        if !cache::LIMITS_MIB.contains(&preferences.cache_limit_mib) {
            preferences.cache_limit_mib = cache::DEFAULT_LIMIT_MIB;
        }
        studio::configure(ctx);
        let mut app = Self {
            agent: catalog::client(),
            query: String::new(),
            page: Page::Home,
            history: Vec::new(),
            forward: Vec::new(),
            queue_open: false,
            search_due: None,
            artwork: studio::Artwork::default(),
            album_art: studio::Artwork::default(),
            visualizer: visualizer::Visualizer::default(),
            wallpaper_lyrics: wallpaper_lyrics::Widget::default(),
            #[cfg(target_os = "linux")]
            wallpaper_lyrics_import: None,
            #[cfg(target_os = "linux")]
            visualizer_import: None,
            theme: theme::AnimatedPalette::new(
                ctx,
                preferences.fallback_color,
                preferences.pure_black,
            ),
            thumbnails: Default::default(),
            account: None,
            login: None,
            login_error: None,
            imported_cache: library::kotlin_cache(),
            native_cache: cache::entries(preferences.cache_limit_mib, None),
            cache_job: None,
            cache_attempted: false,
            playback_started: None,
            results: Ok(Vec::new()),
            sections: Vec::new(),
            search_category: None,
            filtered_results: None,
            filter_request: None,
            supplemental_songs: None,
            pending: None,
            player: None,
            playback_context: ctx.clone(),
            media_controls,
            media_events,
            published_media_title: None,
            published_media_state: None,
            current: None,
            playback_source: None,
            current_track: None,
            lyrics: None,
            lyrics_pending: None,
            lyrics_activity: None,
            lyrics_offset: 0.0,
            lyrics_lookup: None,
            playback_status: String::new(),
            active: false,
            local_path: String::new(),
            playlist_editor: None,
            playlist_picker: None,
            playlist_delete: None,
            download_queue: VecDeque::new(),
            download_job: None,
            library_status: None,
            preferences,
            queue: VecDeque::new(),
            played: Vec::new(),
        };
        app.load(ctx, Page::Home);
        app
    }

    fn navigate(&mut self, ctx: &egui::Context, page: Page) {
        if page != self.page {
            if !matches!((&self.page, &page), (Page::Search(_), Page::Search(_))) {
                self.history.push(self.page.clone());
            }
            self.forward.clear();
        }
        self.load(ctx, page);
    }

    fn history_move(&mut self, ctx: &egui::Context, forward: bool) {
        let (from, to) = if forward {
            (&mut self.forward, &mut self.history)
        } else {
            (&mut self.history, &mut self.forward)
        };
        if let Some(page) = from.pop() {
            to.push(self.page.clone());
            self.query = if let Page::Search(query) = &page {
                query.clone()
            } else {
                String::new()
            };
            self.load(ctx, page);
        }
    }

    fn load(&mut self, ctx: &egui::Context, page: Page) {
        self.lyrics_activity = None;
        self.search_due = None;
        if page != self.page {
            self.search_category = None;
        }
        self.sections.clear();
        self.filtered_results = None;
        self.filter_request = None;
        self.supplemental_songs = None;
        if matches!(page, Page::Cached) {
            self.imported_cache = library::kotlin_cache();
            self.refresh_native_cache();
        }
        self.page = page.clone();
        if matches!(
            page,
            Page::Liked
                | Page::Local
                | Page::Downloads
                | Page::Cached
                | Page::LocalPlaylist(_)
                | Page::Settings
        ) || matches!(&page, Page::Search(query) if query.is_empty())
        {
            self.pending = None;
            self.results = Ok(Vec::new());
            return;
        }
        let agent = self.agent.clone();
        let ctx = ctx.clone();
        let account = self.account.clone();
        let (send, receive) = mpsc::channel();
        self.pending = Some(receive);
        std::thread::spawn(move || {
            let result = match page {
                Page::Liked
                | Page::Local
                | Page::Downloads
                | Page::Cached
                | Page::LocalPlaylist(_)
                | Page::Settings => return,
                Page::Home => catalog::home(&agent)
                    .map(|(tracks, sections)| CatalogContent::Home(tracks, sections)),
                Page::Search(query) => {
                    catalog::search(&agent, &query).map(CatalogContent::Sections)
                }
                Page::Browse { id, .. } => {
                    catalog::explore(&agent, &id).map(CatalogContent::Sections)
                }
                Page::Playlist { id, .. } => account
                    .ok_or("Sign in to open YouTube playlists.".into())
                    .and_then(|account| account.tracks(&agent, &id))
                    .map(CatalogContent::Tracks),
            };
            let _ = send.send(result);
            ctx.request_repaint();
        });
    }

    fn sign_in(&mut self, ctx: &egui::Context) {
        let ctx = ctx.clone();
        let agent = self.agent.clone();
        let (send, receive) = mpsc::channel();
        self.login = Some(receive);
        self.login_error = None;
        std::thread::spawn(move || {
            let _ = send.send(account::sign_in(&agent));
            ctx.request_repaint();
        });
    }

    fn lyrics_track(&self) -> Option<Track> {
        let metadata = self.player.as_ref().and_then(Player::metadata);
        if let Some(mut track) = self.current_track.clone() {
            if let Some(metadata) = &metadata {
                if track.artist.is_empty()
                    && let Some(artist) = &metadata.artist
                {
                    track.artist.clone_from(artist);
                }
                if track.album.is_none() {
                    track.album.clone_from(&metadata.album);
                }
            }
            return Some(track);
        }
        let metadata = metadata?;
        Some(Track {
            id: self.playback_source.clone()?,
            title: metadata.title.clone().or_else(|| self.current.clone())?,
            artist: metadata.artist.clone()?,
            album: metadata.album.clone(),
            artwork: None,
            duration_ms: None,
        })
    }

    fn load_lyrics(&mut self, ctx: &egui::Context) {
        if self.lyrics_pending.is_some() {
            return;
        }
        let Some(track) = self.lyrics_track().filter(|track| !track.title.is_empty()) else {
            return;
        };
        let duration = self
            .player
            .as_ref()
            .and_then(|player| player.number(c"duration"))
            .or_else(|| track.duration_ms.map(|ms| ms as f64 / 1000.0))
            .filter(|seconds| *seconds >= 1.0);
        if let Some(previous) = &self.lyrics_lookup {
            let duration_changed = duration
                .is_some_and(|new| previous.duration.is_none_or(|old| (old - new).abs() > 2.0));
            let better_artist = previous.artist.is_empty() && !track.artist.is_empty();
            let better_album = previous.album.is_none() && track.album.is_some();
            if !duration_changed && !better_artist && !better_album {
                return;
            }
        }
        self.lyrics_lookup = Some(LyricsLookup {
            duration,
            artist: track.artist.clone(),
            album: track.album.clone(),
        });
        let ctx = ctx.clone();
        let agent = self.agent.clone();
        let (send, receive) = mpsc::channel();
        self.lyrics_pending = Some((track.id.clone(), receive));
        std::thread::spawn(move || {
            let _ = send.send(lyrics::load(&agent, &track, duration));
            ctx.request_repaint();
        });
    }

    fn update_theme(&mut self, ctx: &egui::Context) {
        let artwork = self
            .current_track
            .as_ref()
            .and_then(|track| track.artwork.as_deref());
        self.thumbnails.poll(ctx);
        self.album_art.update_with_blur(ctx, artwork);
        let seed = if self.preferences.dynamic_color {
            self.album_art
                .seed_for(artwork)
                .or_else(|| self.thumbnails.seed_for(artwork))
                .unwrap_or_else(|| {
                    if self.album_art.is_loading() {
                        self.theme.target_seed()
                    } else {
                        self.preferences.fallback_color
                    }
                })
        } else {
            self.preferences.fallback_color
        };
        self.theme.update(ctx, seed, self.preferences.pure_black);
    }

    fn appearance(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        studio::eyebrow(ui, "APPEARANCE");
        ui.add_space(3.0);
        studio::settings_card(ui, 0, 3, |ui| {
            let subtitle = if self.preferences.dynamic_color {
                "Theme adapts to the current song's artwork"
            } else {
                "Theme uses your chosen fallback color below"
            };
            studio::settings_row(ui, "✦", "Dynamic color from album art", subtitle, |ui| {
                studio::switch(
                    ui,
                    "Dynamic color from album art",
                    &mut self.preferences.dynamic_color,
                )
            });
        });
        studio::settings_card(ui, 1, 3, |ui| {
            studio::settings_row(
                ui,
                "☾",
                "Pure black background",
                "AMOLED-friendly deep black background across panels",
                |ui| {
                    studio::switch(
                        ui,
                        "Pure black background",
                        &mut self.preferences.pure_black,
                    )
                },
            );
        });
        studio::settings_card(ui, 2, 3, |ui| {
            let subtitle = if self.preferences.dynamic_color {
                "Used when no album art is available"
            } else {
                "Active — dynamic color is off"
            };
            studio::settings_row(ui, "◉", "Fallback theme color", subtitle, |_| {});
            ui.horizontal_wrapped(|ui| {
                ui.add_space(56.0);
                ui.spacing_mut().item_spacing.x = 10.0;
                for (label, seed) in theme::SWATCHES {
                    let (rect, response) =
                        ui.allocate_exact_size(egui::Vec2::splat(36.0), egui::Sense::click());
                    let selected = seed == self.preferences.fallback_color;
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::SelectableLabel,
                            true,
                            selected,
                            label,
                        )
                    });
                    let alpha = if self.preferences.dynamic_color && !response.hovered() {
                        0.45
                    } else {
                        1.0
                    };
                    ui.painter().circle_filled(
                        rect.center(),
                        18.0,
                        theme::rgb(seed).gamma_multiply(alpha),
                    );
                    if selected {
                        ui.painter().circle_stroke(
                            rect.center(),
                            16.5,
                            egui::Stroke::new(3.0_f32, p.text.gamma_multiply(alpha)),
                        );
                        ui.painter().line_segment(
                            [
                                rect.center() + egui::vec2(-6.0, 0.0),
                                rect.center() + egui::vec2(-2.0, 4.0),
                            ],
                            egui::Stroke::new(2.0_f32, p.text),
                        );
                        ui.painter().line_segment(
                            [
                                rect.center() + egui::vec2(-2.0, 4.0),
                                rect.center() + egui::vec2(6.0, -5.0),
                            ],
                            egui::Stroke::new(2.0_f32, p.text),
                        );
                    }
                    if response.on_hover_text(label).clicked() {
                        self.preferences.fallback_color = seed;
                    }
                }
            });
        });
    }

    fn top_bar(&mut self, ctx: &egui::Context) {
        let p = theme::palette(ctx);
        egui::TopBottomPanel::top("navigation")
            .frame(studio::panel(p.low, 12, 10))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if studio::brand(ui) {
                        self.query.clear();
                        self.navigate(ctx, Page::Home);
                    }
                    ui.add_space(8.0);
                    if studio::icon_button(ui, "←", "Back", !self.history.is_empty()).clicked() {
                        self.history_move(ctx, false);
                    }
                    if studio::icon_button(ui, "→", "Forward", !self.forward.is_empty()).clicked()
                    {
                        self.history_move(ctx, true);
                    }
                    let width = (ui.available_width() - 106.0).clamp(156.0, 520.0);
                    let search_id = egui::Id::new("global-search");
                    let search = egui::Frame::new()
                        .fill(p.low)
                        .stroke(egui::Stroke::new(1.0_f32, p.outline_variant))
                        .corner_radius(12)
                        .inner_margin(egui::Margin::symmetric(10, 9))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (icon, _) = ui.allocate_exact_size(
                                    egui::vec2(20.0, 20.0),
                                    egui::Sense::hover(),
                                );
                                studio::icon(ui.painter(), icon.center(), "⌕", p.muted);
                                let response = ui.add_sized(
                                    [width - 83.0, 36.0],
                                    egui::TextEdit::singleline(&mut self.query)
                                        .id(search_id)
                                        .frame(false)
                                        .char_limit(200)
                                        .hint_text("Search songs, artists, albums..."),
                                );
                                if response.gained_focus() {
                                    self.lyrics_activity = None;
                                }
                                if response.changed() {
                                    self.search_due =
                                        Some(Instant::now() + Duration::from_millis(320));
                                }
                                if self.query.is_empty() {
                                    ui.label(
                                        RichText::new(if cfg!(target_os = "macos") {
                                            "⌘ K"
                                        } else {
                                            "Ctrl K"
                                        })
                                        .size(11.0)
                                        .color(p.muted),
                                    );
                                } else if studio::action(ui, "×", "Clear search").clicked() {
                                    self.query.clear();
                                    self.navigate(ctx, Page::Search(String::new()));
                                    ctx.memory_mut(|memory| memory.request_focus(search_id));
                                }
                                if response.lost_focus()
                                    && ctx.input(|input| input.key_pressed(egui::Key::Enter))
                                {
                                    self.search_due = Some(Instant::now());
                                }
                            });
                        });
                    ctx.data_mut(|data| {
                        data.insert_temp(
                            egui::Id::new("global-search-bounds"),
                            search.response.rect,
                        );
                    });
                    if let Some(due) = self.search_due {
                        if Instant::now() >= due && self.pending.is_none() {
                            self.navigate(ctx, Page::Search(self.query.trim().to_owned()));
                        } else {
                            ctx.request_repaint_after(
                                due.saturating_duration_since(Instant::now())
                                    .max(Duration::from_millis(20)),
                            );
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(account) = &self.account {
                            let initial: String = account
                                .name
                                .split_whitespace()
                                .take(2)
                                .filter_map(|part| part.chars().next())
                                .collect();
                            if ui
                                .button(initial.to_uppercase())
                                .on_hover_text("Account settings")
                                .clicked()
                            {
                                self.navigate(ctx, Page::Settings);
                            }
                        } else if self.login.is_some() {
                            ui.spinner();
                        } else if ui
                            .add_sized(
                                [86.0, 32.0],
                                egui::Button::new("↪  Sign In").corner_radius(15),
                            )
                            .clicked()
                        {
                            self.sign_in(ctx);
                        }
                    });
                });
            });
    }

    fn sidebar(&mut self, ctx: &egui::Context) {
        let p = theme::palette(ctx);
        let compact = self.preferences.collapsed_library || ctx.screen_rect().width() < 700.0;
        let width = ctx.screen_rect().width();
        let width = if compact {
            58.0
        } else if width < 820.0 {
            180.0
        } else if width < 1100.0 {
            208.0
        } else if width < 1200.0 {
            228.0
        } else if width < 1600.0 {
            252.0
        } else {
            276.0
        };
        egui::SidePanel::left("library")
            .exact_width(width)
            .resizable(false)
            .frame(studio::panel(p.low, 8, 8))
            .show(ctx, |ui| {
                if compact {
                    if studio::nav(ui, "☰", "Expand library", false, true) {
                        self.preferences.collapsed_library = false;
                    }
                } else {
                    ui.horizontal(|ui| {
                        ui.add_space(9.0);
                        studio::heading(ui, "Library", 22.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if studio::action(ui, "☰", "Collapse library").clicked() {
                                self.preferences.collapsed_library = true;
                            }
                        });
                    });
                }
                self.nav_row(ui, "⌂", "Home", Page::Home, compact);
                if studio::nav(
                    ui,
                    "⌕",
                    "Search",
                    matches!(self.page, Page::Search(_)),
                    compact,
                ) {
                    self.navigate(ctx, Page::Search(self.query.trim().to_owned()));
                    ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("global-search")));
                }
                ui.add_space(8.0);
                studio::rule(ui);
                ui.add_space(5.0);
                if !compact {
                    ui.horizontal(|ui| {
                        studio::eyebrow(ui, "PLAYLISTS");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if studio::action(ui, "+", "Create playlist").clicked() {
                                self.playlist_editor = Some(PlaylistEditor {
                                    id: None,
                                    name: String::new(),
                                    request_focus: true,
                                });
                            }
                        });
                    });
                }
                let account = self.account.clone();
                egui::ScrollArea::vertical()
                    .id_salt("library-playlists")
                    .min_scrolled_height(0.0)
                    .max_height((ui.available_height() - 92.0).max(10.0))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if compact {
                            self.nav_row(ui, "♥", "Liked Songs", Page::Liked, true);
                            self.nav_row(ui, "↓", "Downloads", Page::Downloads, true);
                            self.nav_row(ui, "↻", "Cached", Page::Cached, true);
                        } else {
                            if studio::playlist_row(
                                ui,
                                "♥",
                                "Liked Songs",
                                "Playlist · Auto",
                                self.page == Page::Liked,
                            ) {
                                self.navigate(ctx, Page::Liked);
                            }
                        }

                        if !compact {
                            let playlists: Vec<_> = self
                                .preferences
                                .local_playlists
                                .iter()
                                .map(|playlist| {
                                    (
                                        playlist.id.clone(),
                                        playlist.name.clone(),
                                        playlist.tracks.len(),
                                    )
                                })
                                .collect();
                            for (id, name, count) in playlists {
                                let route = Page::LocalPlaylist(id);
                                if studio::playlist_row(
                                    ui,
                                    "♫",
                                    &name,
                                    &format!("Playlist · {count} songs"),
                                    self.page == route,
                                ) {
                                    self.navigate(ctx, route);
                                }
                            }
                        }
                        if !compact
                            && studio::playlist_row(
                                ui,
                                "↓",
                                "Downloads",
                                "Playlist · Offline",
                                self.page == Page::Downloads,
                            )
                        {
                            self.navigate(ctx, Page::Downloads);
                        }
                        if !compact
                            && studio::playlist_row(
                                ui,
                                "↻",
                                "Cached",
                                &format!(
                                    "Playlist · {} songs",
                                    self.imported_cache.len() + self.native_cache.len()
                                ),
                                self.page == Page::Cached,
                            )
                        {
                            self.navigate(ctx, Page::Cached);
                        }
                        if !compact {
                            studio::eyebrow(ui, "YouTube Playlists");
                            if self.account.is_none() {
                                ui.label(
                                    RichText::new("Sign in to see your YouTube playlists")
                                        .size(12.0)
                                        .color(p.muted),
                                );
                            }
                        }
                        if let Some(account) = account {
                            for (id, title) in &account.playlists {
                                self.nav_row(
                                    ui,
                                    "♫",
                                    title,
                                    Page::Playlist {
                                        id: id.clone(),
                                        title: title.clone(),
                                    },
                                    compact,
                                );
                            }
                        }
                    });
                studio::rule(ui);
                if studio::nav(ui, "≡", "Queue", self.queue_open, compact) {
                    self.queue_open = !self.queue_open;
                }
                self.nav_row(ui, "⚙", "Settings", Page::Settings, compact);
            });
    }

    fn nav_row(&mut self, ui: &mut egui::Ui, icon: &str, label: &str, page: Page, compact: bool) {
        if studio::nav(ui, icon, label, self.page == page, compact) {
            self.navigate(ui.ctx(), page);
        }
    }

    fn home_intro(&mut self, ui: &mut egui::Ui) {
        let current = self.current_track.clone();
        let feature = current
            .clone()
            .or_else(|| self.results.as_ref().ok()?.first().cloned());
        let art = if current.is_some() {
            self.album_art
                .texture_for(current.as_ref().and_then(|track| track.artwork.as_deref()))
        } else {
            self.artwork.update(
                ui.ctx(),
                feature.as_ref().and_then(Track::cover_url).as_deref(),
            )
        };
        let playing = current.as_ref().map(|_| {
            self.active
                && self
                    .player
                    .as_ref()
                    .and_then(|player| player.flag(c"pause"))
                    == Some(false)
        });
        if studio::hero(
            ui,
            feature
                .as_ref()
                .map(|track| (track.title.as_str(), track.artist.as_str())),
            art,
            playing,
        ) {
            if current.is_some() && self.active {
                if let Some(player) = &self.player
                    && let Err(error) = player.command(&["cycle", "pause"])
                {
                    self.playback_status = error;
                }
            } else if let Some(track) = feature {
                self.play_track(track);
            } else {
                self.navigate(ui.ctx(), Page::Search(String::new()));
                ui.ctx()
                    .memory_mut(|memory| memory.request_focus(egui::Id::new("global-search")));
            }
        }
        ui.add_space(20.0);
        studio::heading(ui, "Collection", 22.0);
        ui.add_space(6.0);
        studio::rule(ui);
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 16.0) / 3.0;
            for (label, page) in [
                ("♥  Liked songs", Page::Liked),
                ("↓  Downloads", Page::Downloads),
                ("↻  Cached", Page::Cached),
            ] {
                if ui
                    .add_sized([width, 36.0], egui::Button::new(label).frame(false))
                    .clicked()
                {
                    self.navigate(ui.ctx(), page);
                }
            }
        });
        studio::rule(ui);
        ui.add_space(14.0);
    }

    fn home_mix(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let mut selected = None;
        let fallback;
        let sections = if self.sections.is_empty() {
            let Ok(tracks) = &self.results else {
                return;
            };
            fallback = [Section {
                title: "Song mixes".into(),
                items: tracks.iter().cloned().map(Item::Song).collect(),
            }];
            fallback.as_slice()
        } else {
            self.sections.as_slice()
        };
        for (section_index, section) in sections.iter().enumerate() {
            studio::heading(ui, &section.title, 22.0);
            ui.add_space(10.0);
            egui::ScrollArea::horizontal()
                .id_salt(("home-carousel", section_index))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 18.0;
                        for item in &section.items {
                            let (_, title, detail, url) = item.parts();
                            let song_art = match item {
                                Item::Song(track) => track.cover_url(),
                                _ => None,
                            };
                            let url = song_art.as_deref().or(url);
                            let radius = if item.category() == Category::Artist {
                                76
                            } else {
                                12
                            };
                            let (card, response) = ui.allocate_exact_size(
                                egui::vec2(152.0, 198.0),
                                egui::Sense::click(),
                            );
                            response.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title)
                            });
                            if response.on_hover_text(title).clicked() {
                                selected = Some(item.clone());
                            }
                            let mut contents = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(card)
                                    .layout(egui::Layout::top_down(egui::Align::Min)),
                            );
                            let image =
                                egui::Rect::from_min_size(card.min, egui::Vec2::splat(152.0));
                            contents.allocate_space(image.size());
                            if let Some(texture) = self.thumbnails.thumbnail(&contents, image, url)
                            {
                                studio::rounded_artwork(&contents, image, texture, radius);
                            } else {
                                contents.painter().rect_filled(image, radius, p.high);
                                studio::icon(contents.painter(), image.center(), "♫", p.muted);
                            }
                            contents
                                .add(egui::Label::new(RichText::new(title).strong()).truncate());
                            if !detail.is_empty() {
                                contents.add(
                                    egui::Label::new(RichText::new(detail).color(p.muted))
                                        .truncate(),
                                );
                            }
                        }
                    });
                });
            ui.add_space(18.0);
        }
        match selected {
            Some(Item::Song(track)) => self.play_track(track),
            Some(Item::Browse {
                category,
                id,
                title,
                ..
            }) => self.navigate(
                ui.ctx(),
                Page::Browse {
                    category,
                    id,
                    title,
                },
            ),
            None => {}
        }
    }

    fn search_history(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        ui.label(RichText::new("Find tracks, artists, albums, and playlists.").color(p.muted));
        if self.preferences.recent_searches.is_empty() {
            if ui.button("Find music").clicked() {
                ui.ctx()
                    .memory_mut(|memory| memory.request_focus(egui::Id::new("global-search")));
            }
            return;
        }
        let history = self.preferences.recent_searches.clone();
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            studio::heading(ui, "Recently played from search", 16.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Clear").clicked() {
                    self.preferences.recent_searches.clear();
                }
            });
        });
        studio::rule(ui);
        for track in history {
            if studio::playlist_row(ui, "▶", &track.title, &track.artist, false) {
                self.play_search_track(track);
            }
        }
    }

    fn play_search_track(&mut self, track: Track) {
        self.play_track(track.clone());
        if self
            .current_track
            .as_ref()
            .is_some_and(|playing| playing.id == track.id)
        {
            self.preferences
                .recent_searches
                .retain(|entry| entry.id != track.id);
            self.preferences.recent_searches.insert(0, track);
            self.preferences.recent_searches.truncate(10);
        }
    }

    fn select_search_category(&mut self, ctx: &egui::Context, category: Option<Category>) {
        if self.search_category == category {
            return;
        }
        self.search_category = category;
        self.filtered_results = None;
        self.filter_request = None;
        if let Some(category) = category
            && let Page::Search(query) = &self.page
            && !(category == Category::Song && self.supplemental_songs.is_some())
            && !self
                .sections
                .iter()
                .flat_map(|section| &section.items)
                .any(|item| item.category() == category)
        {
            let query = query.clone();
            let agent = self.agent.clone();
            let ctx = ctx.clone();
            let (send, receive) = mpsc::channel();
            self.filter_request = Some(receive);
            std::thread::spawn(move || {
                let _ = send.send(catalog::search_category(&agent, &query, category));
                ctx.request_repaint();
            });
        }
    }

    fn catalog_view(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        if self.pending.is_some()
            || (self.search_due.is_some() && matches!(self.page, Page::Search(_)))
        {
            ui.centered_and_justified(|ui| ui.spinner());
            return;
        }
        if let Err(error) = &self.results {
            ui.label(RichText::new("Couldn’t load results").strong());
            ui.label(error);
            if ui.button("Retry").clicked() {
                self.load(ui.ctx(), self.page.clone());
            }
            return;
        }
        let is_search = matches!(self.page, Page::Search(_));
        if is_search && !self.sections.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for category in [
                    None,
                    Some(Category::Song),
                    Some(Category::Album),
                    Some(Category::Artist),
                    Some(Category::Playlist),
                ] {
                    let selected = self.search_category == category;
                    let label = category.map_or("All", Category::label);
                    let caption = label;
                    let response = ui.add(
                        egui::Button::new(RichText::new(caption).size(13.0).color(if selected {
                            p.on_selected
                        } else {
                            p.text
                        }))
                        .fill(if selected { p.selected } else { p.background })
                        .stroke(egui::Stroke::new(
                            1.0_f32,
                            if selected {
                                p.selected
                            } else {
                                p.outline_variant
                            },
                        ))
                        .corner_radius(16)
                        .min_size(egui::vec2(56.0, 32.0)),
                    );
                    if response.clicked() {
                        self.select_search_category(ui.ctx(), category);
                    }
                }
            });
            ui.add_space(8.0);
        }

        if self.filter_request.is_some() {
            ui.centered_and_justified(|ui| ui.spinner());
            return;
        }
        let sections = match &self.filtered_results {
            Some(Ok(results)) => results,
            Some(Err(error)) => {
                ui.label(error);
                return;
            }
            None => &self.sections,
        };
        enum Action {
            TrackMenu(TrackAction),
            Open(Item),
            Enqueue(Track),
            Like(Track),
        }
        let mut selected = None;
        let mut has_items = false;
        let mut seen = std::collections::HashSet::new();
        egui::ScrollArea::vertical()
            .id_salt((self.page.scroll_id(), self.search_category))
            .show(ui, |ui| {
                for section in sections {
                    let items = section
                        .items
                        .iter()
                        .filter(|item| {
                            if let Some(category) = self.search_category {
                                category == item.category() && seen.insert(item.parts().0)
                            } else {
                                true
                            }
                        })
                        .collect::<Vec<_>>();
                    if items.is_empty() {
                        continue;
                    }
                    has_items = true;
                    if self.search_category.is_none() {
                        ui.add_space(8.0);
                        studio::heading(ui, &section.title, 16.0);
                    }
                    for item in items {
                        let (_, title, detail, url) = item.parts();
                        let song_art = match item {
                            Item::Song(track) => track.cover_url(),
                            _ => None,
                        };
                        let url = song_art.as_deref().or(url);
                        let radius = if item.category() == Category::Artist {
                            24
                        } else {
                            6
                        };
                        let (mut row, response) = studio::clickable_row(ui, 52.0, title);
                        if response.clicked() {
                            selected = Some(Action::Open(item.clone()));
                        }
                        {
                            let ui = &mut row;
                            let (cover, _) = ui
                                .allocate_exact_size(egui::Vec2::splat(44.0), egui::Sense::hover());
                            let texture = self.thumbnails.thumbnail(ui, cover, url);
                            if let Some(texture) = texture {
                                studio::rounded_artwork(ui, cover, texture, radius);
                            } else {
                                ui.painter().rect_filled(cover, radius, p.high);
                            }
                            if texture.is_none() || response.hovered() {
                                studio::icon(
                                    ui.painter(),
                                    cover.center(),
                                    if matches!(item, Item::Song(_)) {
                                        "▶"
                                    } else {
                                        "♫"
                                    },
                                    p.text,
                                );
                            }
                            ui.add_space(4.0);
                            let width = (ui.available_width() - 130.0).max(30.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(width, 40.0),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    ui.set_width(width);
                                    ui.add(
                                        egui::Label::new(RichText::new(title).strong()).truncate(),
                                    );
                                    let detail = if detail.is_empty() {
                                        item.category().singular()
                                    } else {
                                        detail
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(detail).size(12.0).color(p.muted),
                                        )
                                        .truncate(),
                                    );
                                },
                            );
                            if let Item::Song(track) = item {
                                if studio::action(ui, "≡", "Add to end of queue").clicked() {
                                    selected = Some(Action::Enqueue(track.clone()));
                                }
                                let liked = self
                                    .preferences
                                    .liked
                                    .iter()
                                    .any(|entry| entry.id == track.id);
                                if studio::action(
                                    ui,
                                    if liked { "♥" } else { "+" },
                                    if liked {
                                        "Remove from Liked Songs"
                                    } else {
                                        "Like track"
                                    },
                                )
                                .clicked()
                                {
                                    selected = Some(Action::Like(track.clone()));
                                }
                                if let Some(choice) = track_menu(
                                    ui,
                                    track,
                                    &self.preferences,
                                    &self.page,
                                    self.download_job.is_some(),
                                ) {
                                    selected = Some(Action::TrackMenu(choice));
                                }
                            } else if studio::action(ui, "→", "Open details").clicked() {
                                selected = Some(Action::Open(item.clone()));
                            }
                        }
                    }
                }
                if !has_items {
                    ui.label("No results found");
                }
            });
        match selected {
            Some(Action::TrackMenu(action)) => self.track_action(action),
            Some(Action::Open(Item::Song(track))) => {
                if is_search {
                    self.play_search_track(track);
                } else {
                    self.play_track(track);
                }
            }
            Some(Action::Open(Item::Browse {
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
            Some(Action::Enqueue(track)) => self.queue.push_back(track),
            Some(Action::Like(track)) => self.toggle_liked(track),
            None => {}
        }
    }

    fn play_collection_at(&mut self, tracks: &[Track], index: usize) {
        if let Some((track, following)) =
            tracks.get(index..).and_then(|tracks| tracks.split_first())
            && self.start_track(track.clone())
        {
            self.played = tracks[..index].to_vec();
            self.queue = following.iter().cloned().collect();
        }
    }

    fn local_playlist_header(&mut self, ui: &mut egui::Ui, playlist: &library::Playlist) {
        let p = theme::palette(ui.ctx());
        let has_songs = !playlist.tracks.is_empty();
        ui.horizontal(|ui| {
            let (cover, _) = ui.allocate_exact_size(egui::Vec2::splat(104.0), egui::Sense::hover());
            ui.painter().rect_filled(cover, 9, p.high);
            studio::queue_mark(ui.painter(), cover.center(), 1.7, p.primary);
            let art: Vec<_> = playlist
                .tracks
                .iter()
                .filter_map(Track::cover_url)
                .take(4)
                .collect();
            if art.len() == 4 {
                for (index, url) in art.iter().enumerate() {
                    let offset = egui::vec2((index % 2) as f32 * 52.0, (index / 2) as f32 * 52.0);
                    let tile =
                        egui::Rect::from_min_size(cover.min + offset, egui::Vec2::splat(52.0));
                    if let Some(texture) = self.thumbnails.thumbnail(ui, tile, Some(url)) {
                        studio::rounded_artwork(ui, tile, texture, 3);
                    }
                }
            } else if let Some(url) = art.first()
                && let Some(texture) = self.thumbnails.thumbnail(ui, cover, Some(url))
            {
                studio::rounded_artwork(ui, cover, texture, 9);
            }
            ui.add_space(10.0);
            ui.vertical(|ui| {
                studio::eyebrow(ui, "LOCAL PLAYLIST");
                ui.add(
                    egui::Label::new(
                        RichText::new(&playlist.name)
                            .family(studio::bold_family())
                            .size(32.0),
                    )
                    .truncate(),
                );
                let count = playlist.tracks.len();
                ui.label(
                    RichText::new(format!(
                        "{count} {}",
                        if count == 1 { "track" } else { "tracks" }
                    ))
                    .color(p.muted),
                );
            });
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if studio::playlist_toolbar_button(ui, "Play", "▶", has_songs, true).clicked() {
                self.play_collection_at(&playlist.tracks, 0);
            }
            if studio::playlist_toolbar_button(ui, "Shuffle", "shuffle", has_songs, false).clicked()
            {
                let mut tracks = playlist.tracks.clone();
                for end in (1..tracks.len()).rev() {
                    let mut bytes = [0_u8; 8];
                    if getrandom::fill(&mut bytes).is_ok() {
                        let index = (u64::from_ne_bytes(bytes) % (end as u64 + 1)) as usize;
                        tracks.swap(index, end);
                    }
                }
                self.play_collection_at(&tracks, 0);
            }
            egui::Popup::menu(&studio::action(ui, "•••", "Playlist actions")).show(|ui| {
                if ui
                    .add_enabled(
                        has_songs && self.download_job.is_none(),
                        egui::Button::new("Download all"),
                    )
                    .clicked()
                {
                    self.download_queue.extend(playlist.tracks.iter().cloned());
                    ui.close();
                }
                if ui.button("Rename").clicked() {
                    self.playlist_editor = Some(PlaylistEditor {
                        id: Some(playlist.id.clone()),
                        name: playlist.name.clone(),
                        request_focus: true,
                    });
                    ui.close();
                }
                if ui.button("Delete").clicked() {
                    self.playlist_delete = Some((playlist.id.clone(), playlist.name.clone()));
                    ui.close();
                }
            });
        });
        ui.add_space(12.0);
        studio::rule(ui);
    }

    fn local_playlist_tracks(&mut self, ui: &mut egui::Ui, playlist: &library::Playlist) {
        let p = theme::palette(ui.ctx());
        if playlist.tracks.is_empty() {
            ui.with_layout(
                egui::Layout::centered_and_justified(egui::Direction::TopDown),
                |ui| {
                    ui.vertical_centered(|ui| {
                        studio::dialog_badge(ui, "♫", 64.0);
                        ui.add_space(10.0);
                        studio::heading(ui, "This playlist is empty", 17.0);
                        ui.label(
                            RichText::new("Add songs from search, cache, or downloads.")
                                .color(p.muted),
                        );
                    });
                },
            );
            return;
        }
        ui.add_space(10.0);
        let playing = self.active
            && self
                .player
                .as_ref()
                .and_then(|player| player.flag(c"pause"))
                == Some(false);
        let mut play = None;
        let mut action = None;
        egui::ScrollArea::vertical()
            .id_salt(("local-playlist-tracks", &playlist.id))
            .show_rows(ui, 60.0, playlist.tracks.len(), |ui, visible| {
                for index in visible {
                    let track = &playlist.tracks[index];
                    let active = playing
                        && self
                            .current_track
                            .as_ref()
                            .is_some_and(|current| current.id == track.id);
                    let (row, response) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 60.0),
                        egui::Sense::click(),
                    );
                    let hovered = ui.rect_contains_pointer(row);
                    if response.clicked() {
                        play = Some(index);
                    }
                    if hovered || active {
                        ui.painter().rect_filled(
                            row,
                            9,
                            if active {
                                p.selected.gamma_multiply(0.30)
                            } else {
                                p.high
                            },
                        );
                    }
                    let mut contents = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(row.shrink2(egui::vec2(8.0, 0.0)))
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    let (number, _) =
                        contents.allocate_exact_size(egui::vec2(18.0, 44.0), egui::Sense::hover());
                    ui.painter().text(
                        number.left_center(),
                        egui::Align2::LEFT_CENTER,
                        index + 1,
                        egui::FontId::proportional(12.0),
                        if active { p.primary } else { p.muted },
                    );
                    let (cover, _) =
                        contents.allocate_exact_size(egui::Vec2::splat(44.0), egui::Sense::hover());
                    ui.painter().rect_filled(cover, 8, p.highest);
                    if let Some(texture) =
                        self.thumbnails
                            .thumbnail(ui, cover, track.cover_url().as_deref())
                    {
                        studio::rounded_artwork(ui, cover, texture, 8);
                    } else {
                        studio::icon(
                            ui.painter(),
                            cover.center(),
                            "♫",
                            p.muted.gamma_multiply(0.6),
                        );
                    }
                    if active {
                        ui.painter()
                            .rect_filled(cover, 8, egui::Color32::from_black_alpha(112));
                        let time = ui.input(|input| input.time) as f32;
                        for (bar, offset) in [-6.0, 0.0, 6.0].into_iter().enumerate() {
                            let height = 5.0 + (time * 7.0 + bar as f32 * 1.7).sin().abs() * 13.0;
                            ui.painter().rect_filled(
                                egui::Rect::from_center_size(
                                    cover.center() + egui::vec2(offset, 0.0),
                                    egui::vec2(3.0, height),
                                ),
                                2,
                                p.primary,
                            );
                        }
                    }
                    contents.add_space(7.0);
                    contents.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if hovered {
                            if studio::action(ui, "trash", "Remove from playlist").clicked() {
                                action = Some(TrackAction::RemoveFromPlaylist(
                                    playlist.id.clone(),
                                    track.id.clone(),
                                ));
                            }
                            let downloaded = self
                                .preferences
                                .downloads
                                .iter()
                                .any(|entry| entry.track.id == track.id);
                            if studio::icon_button(
                                ui,
                                "↓",
                                "Download",
                                !downloaded && self.download_job.is_none(),
                            )
                            .clicked()
                            {
                                action = Some(TrackAction::Download(track.clone()));
                            }
                            if studio::action(ui, "▶", "Play").clicked() {
                                play = Some(index);
                            }
                        }
                        let duration = track
                            .duration_ms
                            .map_or_else(|| "—".to_owned(), |ms| format_time(ms as f64 / 1000.0));
                        ui.label(RichText::new(duration).size(12.0).color(p.muted));
                        let width = ui.available_width();
                        ui.allocate_ui_with_layout(
                            egui::vec2(width, 38.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(width);
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&track.title)
                                            .size(15.0)
                                            .family(studio::bold_family())
                                            .color(if active { p.primary } else { p.text }),
                                    )
                                    .truncate(),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&track.artist).size(12.0).color(p.muted),
                                    )
                                    .truncate(),
                                );
                            },
                        );
                    });
                    response.context_menu(|ui| {
                        if ui.button("Add to playlist").clicked() {
                            action = Some(TrackAction::AddToPlaylist(track.clone()));
                            ui.close();
                        }
                    });
                }
            });
        if let Some(action) = action {
            self.track_action(action);
        } else if let Some(index) = play {
            self.play_collection_at(&playlist.tracks, index);
        }
    }

    fn create_playlist(&mut self, name: String, track: Option<Track>) -> Option<String> {
        match library::id() {
            Ok(id) => {
                self.preferences.local_playlists.insert(
                    0,
                    library::Playlist {
                        id: id.clone(),
                        name,
                        tracks: track.into_iter().collect(),
                    },
                );
                Some(id)
            }
            Err(error) => {
                self.library_status = Some(error);
                None
            }
        }
    }

    fn playlist_dialog(&mut self, ctx: &egui::Context) {
        let p = theme::palette(ctx);
        let frame = egui::Frame::new()
            .fill(p.high)
            .corner_radius(28)
            .inner_margin(24)
            .stroke(egui::Stroke::new(1.0_f32, p.outline_variant));
        if let Some(editor) = &mut self.playlist_editor {
            let create = editor.id.is_none();
            let mut confirm = false;
            let modal = egui::Modal::new(egui::Id::new("playlist-editor"))
                .frame(frame)
                .show(ctx, |ui| {
                    ui.set_width((ctx.screen_rect().width() - 64.0).min(372.0));
                    ui.vertical_centered(|ui| {
                        studio::dialog_badge(ui, if create { "queue" } else { "edit" }, 56.0);
                        ui.add_space(16.0);
                        studio::heading(
                            ui,
                            if create {
                                "Create playlist"
                            } else {
                                "Rename playlist"
                            },
                            24.0,
                        );
                        ui.label(
                            RichText::new(if create {
                                "Enter a name for your new playlist"
                            } else {
                                "Enter a new name for this playlist"
                            })
                            .color(p.muted),
                        );
                    });
                    ui.add_space(14.0);
                    let focus = std::mem::take(&mut editor.request_focus);
                    let enter =
                        studio::playlist_field(ui, &mut editor.name, "Playlist title", focus, true);
                    ui.add_space(14.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let ready = !editor.name.trim().is_empty();
                        confirm = studio::dialog_button(
                            ui,
                            if create { "+   Create" } else { "Save" },
                            ready,
                            true,
                        )
                        .clicked()
                            || (ready && enter);
                        if studio::dialog_button(ui, "Cancel", true, false).clicked() {
                            ui.close();
                        }
                    });
                });
            if confirm {
                let editor = self.playlist_editor.take().unwrap();
                let name = editor.name.trim().to_owned();
                if let Some(id) = editor.id {
                    if let Some(playlist) = self
                        .preferences
                        .local_playlists
                        .iter_mut()
                        .find(|playlist| playlist.id == id)
                    {
                        playlist.name = name;
                    }
                } else if let Some(id) = self.create_playlist(name, None) {
                    self.navigate(ctx, Page::LocalPlaylist(id));
                }
            } else if modal.should_close() {
                self.playlist_editor = None;
            }
        }

        if let Some((id, name)) = &self.playlist_delete {
            let mut delete = false;
            let modal = egui::Modal::new(egui::Id::new("playlist-delete"))
                .frame(frame)
                .show(ctx, |ui| {
                    ui.set_width((ctx.screen_rect().width() - 64.0).min(360.0));
                    ui.vertical_centered(|ui| {
                        studio::dialog_badge(ui, "×", 56.0);
                        studio::heading(ui, "Delete playlist?", 24.0);
                        ui.label(format!("Delete “{name}” from your library?"));
                    });
                    ui.add_space(14.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        delete = studio::dialog_button(ui, "Delete", true, true).clicked();
                        if studio::dialog_button(ui, "Cancel", true, false).clicked() {
                            ui.close();
                        }
                    });
                });
            if delete {
                let id = id.clone();
                self.playlist_delete = None;
                self.preferences
                    .local_playlists
                    .retain(|playlist| playlist.id != id);
                self.navigate(ctx, Page::Home);
                let deleted = Page::LocalPlaylist(id);
                self.history.retain(|page| page != &deleted);
                self.forward.retain(|page| page != &deleted);
            } else if modal.should_close() {
                self.playlist_delete = None;
            }
        }

        let Some((track, name)) = &mut self.playlist_picker else {
            return;
        };
        let mut selected = None;
        let mut create = false;
        let modal = egui::Modal::new(egui::Id::new("playlist-picker"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 64.0).min(380.0));
                ui.horizontal(|ui| {
                    studio::dialog_badge(ui, "queue", 38.0);
                    studio::heading(ui, "Add to playlist", 22.0);
                });
                ui.add_space(10.0);
                studio::playlist_card(ui, "♫", &track.title, &track.artist, |_| {});
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .max_height((ctx.screen_rect().height() * 0.36).clamp(56.0, 240.0))
                    .show(ui, |ui| {
                        if self.preferences.local_playlists.is_empty() {
                            ui.label(
                                RichText::new("No playlists yet. Create one below.").color(p.muted),
                            );
                        }
                        for playlist in &self.preferences.local_playlists {
                            let added = playlist.tracks.iter().any(|entry| entry.id == track.id);
                            let count = playlist.tracks.len();
                            let detail =
                                format!("{count} {}", if count == 1 { "song" } else { "songs" });
                            studio::playlist_card(ui, "queue", &playlist.name, &detail, |ui| {
                                if studio::dialog_button(
                                    ui,
                                    if added { "Added" } else { "+  Add" },
                                    !added,
                                    true,
                                )
                                .clicked()
                                {
                                    selected = Some(playlist.id.clone());
                                }
                            });
                            ui.add_space(4.0);
                        }
                    });
                ui.add_space(10.0);
                studio::rule(ui);
                ui.label(
                    RichText::new("Create new playlist")
                        .strong()
                        .color(p.primary),
                );
                ui.horizontal(|ui| {
                    let enter = ui
                        .allocate_ui(egui::vec2(ui.available_width() - 48.0, 42.0), |ui| {
                            studio::playlist_field(ui, name, "Playlist name", false, false)
                        })
                        .inner;
                    let ready = !name.trim().is_empty();
                    create = studio::dialog_button(ui, "+", ready, true)
                        .on_hover_text("Create playlist and add song")
                        .clicked()
                        || (ready && enter);
                });
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if studio::dialog_button(ui, "Close", true, false).clicked() {
                        ui.close();
                    }
                });
            });
        if create || selected.is_some() || modal.should_close() {
            let (track, name) = self.playlist_picker.take().unwrap();
            if create {
                self.create_playlist(name.trim().to_owned(), Some(track));
            } else if let Some(playlist) = self
                .preferences
                .local_playlists
                .iter_mut()
                .find(|playlist| selected.as_deref() == Some(&playlist.id))
                && !playlist.tracks.iter().any(|entry| entry.id == track.id)
            {
                playlist.tracks.push(track);
            }
        }
    }

    fn track_action(&mut self, action: TrackAction) {
        match action {
            TrackAction::AddToPlaylist(track) => {
                self.playlist_picker = Some((track, String::new()));
            }
            TrackAction::RemoveFromPlaylist(id, track) => {
                if let Some(playlist) = self
                    .preferences
                    .local_playlists
                    .iter_mut()
                    .find(|playlist| playlist.id == id)
                {
                    playlist.tracks.retain(|item| item.id != track);
                }
            }
            TrackAction::Download(track) => {
                if self.download_job.is_none() && self.download_queue.is_empty() {
                    self.library_status = None;
                    self.download_queue.push_back(track);
                    self.update_download();
                }
            }
        }
    }

    fn update_download(&mut self) {
        if let Some(receiver) = &self.download_job {
            let result = match receiver.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err("The download ended unexpectedly.".into())
                }
                Err(mpsc::TryRecvError::Empty) => return,
            };
            match result {
                Ok(download) => self.preferences.downloads.insert(0, download),
                Err(error) => self.library_status = Some(error),
            }
            self.download_job = None;
        }
        while let Some(track) = self.download_queue.pop_front() {
            if self
                .preferences
                .downloads
                .iter()
                .any(|entry| entry.track.id == track.id)
            {
                continue;
            }
            let (send, receive) = mpsc::channel();
            self.download_job = Some(receive);
            std::thread::spawn(move || {
                let _ = send.send(library::download(track));
            });
            break;
        }
    }

    fn local_input(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let path = ui.add(
                egui::TextEdit::singleline(&mut self.local_path)
                    .id(egui::Id::new("local-file-path"))
                    .hint_text("Path to an audio file")
                    .desired_width(280.0),
            );
            if ui.button("Open").clicked()
                || (path.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)))
            {
                self.open_local(PathBuf::from(self.local_path.trim()));
            }
        });
    }

    fn local_music(&mut self, ui: &mut egui::Ui) {
        if self.preferences.local_files.is_empty() {
            ui.label("Drop an audio file here to add it to your library.");
            return;
        }
        let mut open = None;
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt("local-music")
            .show(ui, |ui| {
                for (index, path) in self.preferences.local_files.iter().enumerate() {
                    let title = path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy();
                    let (mut row, response) = studio::clickable_row(ui, 38.0, &title);
                    if response.on_hover_text(path.display().to_string()).clicked() {
                        open = Some(path.clone());
                    }
                    let (icon, _) =
                        row.allocate_exact_size(egui::Vec2::splat(32.0), egui::Sense::hover());
                    studio::icon(
                        row.painter(),
                        icon.center(),
                        "▶",
                        theme::palette(row.ctx()).primary,
                    );
                    row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if studio::action(ui, "×", "Remove from library").clicked() {
                            remove = Some(index);
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(title).truncate());
                        });
                    });
                }
            });
        if let Some(index) = remove {
            self.preferences.local_files.remove(index);
        }
        if let Some(path) = open {
            self.open_local(path);
        }
    }

    fn lyrics_page(&mut self, ui: &mut egui::Ui) {
        let position = self
            .player
            .as_ref()
            .and_then(|player| player.number(c"time-pos"))
            .unwrap_or(0.0);
        let lyrics_track = self.lyrics_track();
        let title = lyrics_track
            .as_ref()
            .map(|track| track.title.as_str())
            .or(self.current.as_deref())
            .unwrap_or("");
        let artist = lyrics_track
            .as_ref()
            .map_or("", |track| track.artist.as_str());
        let action = lyrics::view(
            ui,
            self.lyrics.as_ref(),
            self.lyrics_pending.is_some(),
            title,
            artist,
            self.theme.accent(),
            (position, self.lyrics_offset),
        );
        if action.close {
            self.lyrics_activity = None;
        }
        if action.resync {
            match &self.lyrics {
                Some(Ok(lyrics::Lyrics::Synced(lines))) => {
                    self.lyrics_offset = lyrics::sync_offset(lines, position, self.lyrics_offset);
                }
                Some(Err(_)) => {
                    self.lyrics = None;
                    self.lyrics_lookup = None;
                    self.load_lyrics(ui.ctx());
                }
                _ => {}
            }
        }
        if let Some(position) = action.seek {
            self.seek((position - self.lyrics_offset).max(0.0));
        }
    }

    fn seek(&mut self, position: f64) {
        if let Some(player) = &self.player
            && let Err(error) = player.command(&["seek", &position.to_string(), "absolute+exact"])
        {
            self.playback_status = error;
        }
    }

    fn toggle_playback(&mut self) {
        if self.active
            && let Some(player) = &self.player
        {
            if let Err(error) = player.command(&["cycle", "pause"]) {
                self.playback_status = error;
            }
        } else if let (Some(title), Some(source)) =
            (self.current.clone(), self.playback_source.clone())
        {
            let track = self.current_track.clone();
            if let Some(player) = &self.player {
                let _ = player.command(&["set", "pause", "no"]);
            }
            if self.play(title, &source) {
                self.current_track = track;
            }
        }
    }

    fn stop_playback(&mut self) {
        if let Some(player) = &self.player {
            match player.command(&["stop"]) {
                Ok(()) => {
                    self.active = false;
                    self.playback_started = None;
                    self.playback_status.clear();
                }
                Err(error) => self.playback_status = error,
            }
        }
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        let modal_open = self.playlist_editor.is_some()
            || self.playlist_picker.is_some()
            || self.playlist_delete.is_some();
        if !modal_open
            && ctx.input_mut(|input| {
                !input.modifiers.alt
                    && !input.modifiers.shift
                    && input.consume_key(egui::Modifiers::COMMAND, egui::Key::K)
            })
        {
            self.lyrics_activity = None;
            ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("global-search")));
        }
        if modal_open {
            return;
        }
        let search = egui::Id::new("global-search");
        if ctx.memory(|memory| memory.has_focus(search)) {
            let bounds =
                ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::new("global-search-bounds")));
            let dismiss = ctx.input_mut(|input| {
                let outside = input.events.iter().any(|event| {
                    matches!(event, egui::Event::PointerButton { pressed: true, pos, .. }
                        if bounds.is_some_and(|bounds| !bounds.contains(*pos)))
                });
                outside || input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
            });
            if dismiss {
                ctx.memory_mut(|memory| memory.surrender_focus(search));
            }
        }
        let typing = ctx.memory(|memory| {
            memory.has_focus(search) || memory.has_focus(egui::Id::new("local-file-path"))
        });
        if !typing && self.current.is_some() {
            for _ in 0..ctx.input_mut(|input| take_playback_space(&mut input.events)) {
                self.toggle_playback();
            }
        }
    }

    fn media_shortcuts(&mut self) {
        while let Ok(event) = self.media_events.try_recv() {
            match event {
                MediaControlEvent::Toggle => self.toggle_playback(),
                MediaControlEvent::Next if !self.queue.is_empty() => self.play_next(),
                MediaControlEvent::Previous => self.play_previous(),
                MediaControlEvent::Stop => self.stop_playback(),
                MediaControlEvent::Play if !self.active => self.toggle_playback(),
                MediaControlEvent::SetPosition(position) if self.active => {
                    self.seek(position.0.as_secs_f64())
                }
                MediaControlEvent::Play | MediaControlEvent::Pause => {
                    if self.active
                        && let Some(player) = &self.player
                    {
                        let pause = if event == MediaControlEvent::Pause {
                            "yes"
                        } else {
                            "no"
                        };
                        if let Err(error) = player.command(&["set", "pause", pause]) {
                            self.playback_status = error;
                        }
                    }
                }
                _ => {}
            }
        }
        let state = self
            .player
            .as_ref()
            .filter(|_| self.active)
            .and_then(|player| player.flag(c"pause"));
        let Some(controls) = &mut self.media_controls else {
            return;
        };
        if self.current != self.published_media_title {
            let duration = self
                .player
                .as_ref()
                .and_then(|player| player.number(c"duration"))
                .and_then(|duration| Duration::try_from_secs_f64(duration).ok());
            let _ = controls.set_metadata(MediaMetadata {
                title: self.current.as_deref(),
                artist: self
                    .current_track
                    .as_ref()
                    .map(|track| track.artist.as_str()),
                duration,
                ..Default::default()
            });
            self.published_media_title = self.current.clone();
        }
        if state != self.published_media_state {
            let progress = self
                .player
                .as_ref()
                .and_then(|player| player.number(c"time-pos"))
                .and_then(|position| Duration::try_from_secs_f64(position).ok())
                .map(MediaPosition);
            let _ = controls.set_playback(match state {
                Some(false) => MediaPlayback::Playing { progress },
                Some(true) => MediaPlayback::Paused { progress },
                None => MediaPlayback::Stopped,
            });
            self.published_media_state = state;
        }
    }

    fn play(&mut self, title: String, source: &str) -> bool {
        let result = (|| {
            if self.player.is_none() {
                let player = Player::new(self.playback_context.clone())?;
                player.command(&["set", "volume", &self.preferences.volume.to_string()])?;
                player.command(&[
                    "set",
                    "mute",
                    if self.preferences.muted { "yes" } else { "no" },
                ])?;
                self.player = Some(player);
            }
            let player = self.player.as_ref().ok_or("Player unavailable.")?;
            player.command(&["loadfile", source, "replace"])?;
            player.command(&["set", "pause", "no"])
        })();
        match result {
            Ok(()) => {
                self.current = Some(title);
                self.playback_source = Some(source.to_owned());
                self.current_track = None;
                self.cache_attempted = false;
                self.playback_started = None;
                self.lyrics = None;
                self.lyrics_pending = None;
                self.lyrics_lookup = None;
                self.lyrics_offset = 0.0;
                self.lyrics_activity = self.lyrics_activity.map(|_| Instant::now());
                self.playback_status = "Loading audio…".into();
                self.active = true;
                true
            }
            Err(err) => {
                self.playback_status = err;
                false
            }
        }
    }

    fn play_track(&mut self, track: Track) {
        let previous = self
            .current_track
            .clone()
            .filter(|previous| previous.id != track.id);
        if self.start_track(track)
            && let Some(previous) = previous
        {
            self.played.push(previous);
            if self.played.len() > 100 {
                self.played.remove(0);
            }
        }
    }

    fn start_track(&mut self, mut track: Track) -> bool {
        if !catalog::valid_id(&track.id) {
            self.playback_status = "Invalid track ID.".into();
            return false;
        }
        track.artwork = track.cover_url().map(std::borrow::Cow::into_owned);
        let source = self
            .preferences
            .downloads
            .iter()
            .chain(&self.native_cache)
            .chain(&self.imported_cache)
            .find(|download| download.track.id == track.id && download.path.is_file())
            .and_then(|download| download.path.to_str())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("https://www.youtube.com/watch?v={}", track.id));
        if self.play(track.title.clone(), &source) {
            self.current_track = Some(track);
            true
        } else {
            false
        }
    }

    fn play_next(&mut self) {
        let mut random = [0_u8; 4];
        let index = if self.preferences.shuffle
            && self.queue.len() > 1
            && getrandom::fill(&mut random).is_ok()
        {
            u32::from_ne_bytes(random) as usize % self.queue.len()
        } else {
            0
        };
        if let Some(track) = self.queue.remove(index) {
            if self.preferences.repeat == Repeat::All
                && let Some(current) = self.current_track.clone()
            {
                self.queue.push_back(current);
            }
            self.play_track(track);
        } else if self.preferences.repeat == Repeat::All
            && let Some(current) = self.current_track.clone()
        {
            self.play_track(current);
        }
    }

    fn play_previous(&mut self) {
        if self.active
            && self
                .player
                .as_ref()
                .and_then(|player| player.number(c"time-pos"))
                .is_some_and(|position| position > 3.0)
        {
            self.seek(0.0);
        } else if let Some(previous) = self.played.pop() {
            let current = self.current_track.clone();
            if self.start_track(previous.clone()) {
                if let Some(current) = current {
                    self.queue.push_front(current);
                }
            } else {
                self.played.push(previous);
            }
        }
    }

    fn open_local(&mut self, path: PathBuf) {
        match path.canonicalize() {
            Ok(path) if path.is_file() => {
                let title = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                match path.to_str() {
                    Some(source) => {
                        if self.play(title, source) && !self.preferences.local_files.contains(&path)
                        {
                            self.preferences.local_files.push(path);
                        }
                    }
                    None => self.playback_status = "This filename is not valid UTF-8.".into(),
                }
            }
            _ => self.playback_status = "Enter the path to an existing audio file.".into(),
        }
    }

    fn update_playback(&mut self) {
        let events = self.player.as_ref().map(Player::events).unwrap_or_default();
        for event in events {
            match event {
                PlaybackEvent::Playing => {
                    self.active = true;
                    self.playback_started = Some(Instant::now());
                    self.playback_status.clear();
                }
                PlaybackEvent::Finished => {
                    self.active = false;
                    self.playback_started = None;
                    self.playback_status = "Playback finished.".into();
                    if self.preferences.repeat == Repeat::One
                        && let Some(track) = self.current_track.clone()
                    {
                        self.play_track(track);
                    } else {
                        self.play_next();
                    }
                }
                PlaybackEvent::Failed => {
                    self.active = false;
                    self.playback_started = None;
                    self.playback_status = "Audio failed to load. For YouTube, check your connection and yt-dlp installation.".into();
                }
                PlaybackEvent::Unavailable(message) => {
                    self.active = false;
                    self.playback_started = None;
                    self.player = None;
                    self.playback_status = message;
                }
                PlaybackEvent::CommandError { message, loading } => {
                    if loading {
                        self.active = false;
                        self.playback_started = None;
                    }
                    self.playback_status = message;
                }
            }
        }
    }

    fn refresh_native_cache(&mut self) {
        // Keep the current file open on Windows when the limit changes mid-song.
        let protected = self
            .current_track
            .as_ref()
            .filter(|_| self.active)
            .map(|track| track.id.as_str());
        self.native_cache = cache::entries(self.preferences.cache_limit_mib, protected);
    }

    fn update_cache(&mut self, ctx: &egui::Context) {
        if let Some(job) = &self.cache_job {
            if !matches!(job.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                self.cache_job = None;
                self.refresh_native_cache();
            } else {
                return;
            }
        }
        let limit = self.preferences.cache_limit_mib;
        if !self.active
            || self.cache_attempted
            || limit == 0
            || !self
                .playback_started
                .is_some_and(|start| start.elapsed() >= Duration::from_secs(5))
        {
            return;
        }
        self.cache_attempted = true;
        let Some(track) = self.current_track.clone() else {
            return;
        };
        if self
            .native_cache
            .iter()
            .chain(&self.imported_cache)
            .chain(&self.preferences.downloads)
            .any(|entry| entry.track.id == track.id && entry.path.is_file())
        {
            return;
        }
        let (send, receive) = mpsc::channel();
        self.cache_job = Some(receive);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = cache::remember(track, limit);
            let _ = send.send(());
            ctx.request_repaint();
        });
    }

    fn floating_card(&mut self, ui: &mut egui::Ui) {
        let p = self.theme.floating();
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, 20, p.high);
        let artwork = self
            .current_track
            .as_ref()
            .and_then(|track| track.artwork.as_deref());
        if let Some(texture) = self.album_art.blurred_for(artwork) {
            studio::rounded_artwork(ui, rect, texture, 20);
            ui.painter()
                .rect_filled(rect, 20, p.background.gamma_multiply(0.72));
        }
        let title = self.current.clone().unwrap_or_else(|| "Not playing".into());
        let artist = self
            .current_track
            .as_ref()
            .map(|track| track.artist.clone())
            .unwrap_or_default();
        let playing = self.active
            && self
                .player
                .as_ref()
                .and_then(|player| player.flag(c"pause"))
                == Some(false);
        let mut position = self
            .player
            .as_ref()
            .and_then(|player| player.number(c"time-pos"))
            .unwrap_or(0.0);
        let duration = self
            .player
            .as_ref()
            .and_then(|player| player.number(c"duration"))
            .unwrap_or(0.0);
        let mut seek = false;
        let mut toggle = false;
        let mut next = false;
        let content = egui::Rect::from_min_max(
            rect.min + egui::vec2(13.0, 17.0),
            rect.max - egui::vec2(13.0, 11.0),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(content)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let (cover, _) = child.allocate_exact_size(egui::Vec2::splat(126.0), egui::Sense::hover());
        if let Some(art) = self.album_art.texture_for(artwork) {
            studio::rounded_artwork(&child, cover, art, 10);
        } else {
            child.painter().rect_filled(cover, 10, p.container);
            studio::icon(child.painter(), cover.center(), "♫", p.muted);
        }
        child.add_space(6.0);
        child.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(title).strong().color(p.text)).truncate());
            ui.add(egui::Label::new(RichText::new(artist).size(12.0).color(p.muted)).truncate());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} / {}",
                        format_time(position),
                        format_time(duration)
                    ))
                    .size(11.0)
                    .color(p.muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    toggle =
                        studio::play_button(ui, p, 44.0, playing, self.current.is_some(), false);
                });
            });
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 42.0).max(42.0);
                let max = duration.max(1.0);
                let response = ui
                    .add_enabled_ui(duration > 0.0, |ui| {
                        ui.spacing_mut().slider_width = width;
                        ui.add(egui::Slider::new(&mut position, 0.0..=max).show_value(false))
                            .on_hover_text("Seek")
                    })
                    .inner;
                seek = response.changed();
                next = studio::icon_button(ui, "→", "Next track", !self.queue.is_empty()).clicked();
            });
        });
        if toggle {
            self.toggle_playback();
        }
        if seek {
            self.seek(position);
        }
        if next {
            self.play_next();
        }
        if playing {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        let drag = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() - 42.0, 16.0));
        if ui
            .interact(drag, ui.id().with("float-drag"), egui::Sense::drag())
            .drag_started()
        {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if ui.rect_contains_pointer(rect) {
            let close = egui::Rect::from_min_size(
                rect.right_top() - egui::vec2(32.0, 0.0),
                egui::Vec2::splat(32.0),
            );
            let response = ui.interact(close, ui.id().with("float-close"), egui::Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Close floating player")
            });
            studio::icon(ui.painter(), close.center(), "×", p.muted);
            if response.clicked() {
                self.preferences.floating_player = false;
            }
        }
    }

    fn queue_panel(&mut self, ctx: &egui::Context) {
        let p = theme::palette(ctx);
        let width = (ctx.screen_rect().width() * 0.32).clamp(180.0, 320.0);
        egui::SidePanel::right("play-queue")
            .exact_width(width)
            .resizable(false)
            .frame(studio::panel(p.low, 12, 12))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    studio::heading(ui, "Queue", 20.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if studio::action(ui, "×", "Close queue").clicked() {
                            self.queue_open = false;
                        }
                    });
                });
                studio::rule(ui);
                if self.queue.is_empty() {
                    ui.label(RichText::new("Add a track to play it next.").color(p.muted));
                    return;
                }
                let mut selected = None;
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_rows(ui, 60.0, self.queue.len(), |ui, range| {
                        for index in range {
                            let track = &self.queue[index];
                            ui.horizontal(|ui| {
                                if studio::action(ui, "×", "Remove from queue").clicked() {
                                    selected = Some((index, false));
                                }
                                if studio::playlist_row(ui, "▶", &track.title, &track.artist, false)
                                {
                                    selected = Some((index, true));
                                }
                            });
                        }
                    });
                if let Some((index, play)) = selected
                    && let Some(track) = self.queue.remove(index)
                    && play
                {
                    self.play_track(track);
                }
            });
    }

    fn now_playing_panel(&mut self, ctx: &egui::Context) {
        if !self.preferences.show_now_playing
            || ctx.screen_rect().width() < 900.0
            || self.current.is_none()
        {
            return;
        }
        let p = theme::palette(ctx);
        let width = if ctx.screen_rect().width() < 1100.0 {
            244.0
        } else {
            280.0
        };
        egui::SidePanel::right("now-playing")
            .exact_width(width)
            .resizable(false)
            .frame(studio::panel(p.low, 16, 12))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    studio::heading(ui, "Now playing", 20.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if studio::action(ui, "×", "Close now playing").clicked() {
                            self.preferences.show_now_playing = false;
                        }
                    });
                });
                let current = self.current_track.as_ref();
                let art = current.and_then(|track| track.artwork.as_deref());
                let (rect, _) = ui.allocate_exact_size(
                    egui::Vec2::splat(ui.available_width()),
                    egui::Sense::hover(),
                );
                if let Some(texture) = self.album_art.texture_for(art) {
                    studio::rounded_artwork(ui, rect, texture, 12);
                } else {
                    ui.painter().rect_filled(rect, 12, p.high);
                    studio::icon(ui.painter(), rect.center(), "♫", p.muted);
                }
                ui.add_space(12.0);
                studio::heading(ui, self.current.as_deref().unwrap_or_default(), 22.0);
                if let Some(track) = current {
                    ui.label(RichText::new(&track.artist).color(p.muted));
                    if studio::dialog_button(ui, "Add to playlist", true, false).clicked() {
                        self.playlist_picker = Some((track.clone(), String::new()));
                    }
                }
                ui.add_space(16.0);
                studio::rule(ui);
                studio::heading(ui, "Up next", 16.0);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let mut selected = None;
                    for (index, track) in self.queue.iter().enumerate() {
                        if studio::playlist_row(ui, "▶", &track.title, &track.artist, false) {
                            selected = Some(index);
                        }
                    }
                    if self.queue.is_empty() {
                        ui.label("Your queue is empty.");
                    }
                    if let Some(index) = selected
                        && let Some(track) = self.queue.remove(index)
                    {
                        self.play_track(track);
                    }
                });
            });
    }

    fn player_bar(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let mut position = self
            .player
            .as_ref()
            .and_then(|player| player.number(c"time-pos"))
            .unwrap_or(0.0);
        let duration = self
            .player
            .as_ref()
            .and_then(|player| player.number(c"duration"))
            .unwrap_or(0.0);
        let playing = self.active
            && self
                .player
                .as_ref()
                .and_then(|player| player.flag(c"pause"))
                == Some(false);
        if playing || self.playback_status == "Loading audio…" {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        let seek = ui
            .allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 26.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    studio::transport_slider(
                        ui,
                        "Playback position",
                        &mut position,
                        duration,
                        ui.available_width(),
                        true,
                    )
                },
            )
            .inner;
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 72.0), egui::Sense::hover());
        let middle = rect.center().x;
        let center_width = (rect.width() * 0.36).max(224.0);
        let left = egui::Rect::from_min_max(
            rect.min,
            egui::pos2(middle - center_width / 2.0, rect.max.y),
        );
        let center =
            egui::Rect::from_center_size(rect.center(), egui::vec2(center_width, rect.height()));
        let right = egui::Rect::from_min_max(egui::pos2(center.right(), rect.min.y), rect.max);
        let mut info = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(left)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let current = self.current_track.clone();
        let art = current.as_ref().and_then(|track| track.artwork.as_deref());
        let (cover, _) = info.allocate_exact_size(egui::Vec2::splat(52.0), egui::Sense::hover());
        if let Some(texture) = self.album_art.texture_for(art) {
            studio::rounded_artwork(&info, cover, texture, 7);
        } else {
            info.painter().rect_filled(cover, 7, p.selected);
            studio::icon(info.painter(), cover.center(), "♫", p.on_selected);
        }
        let title = self.current.as_deref().unwrap_or("Not playing");
        let detail = if self.playback_status.is_empty() {
            current.as_ref().map_or("", |track| track.artist.as_str())
        } else {
            &self.playback_status
        };
        let text_width = (info.available_width() - 46.0).clamp(24.0, 132.0);
        info.allocate_ui_with_layout(
            egui::vec2(text_width, 40.0),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                ui.set_max_width(text_width);
                ui.add(egui::Label::new(RichText::new(title).strong()).truncate());
                ui.add(
                    egui::Label::new(RichText::new(detail).size(12.0).color(p.muted)).truncate(),
                );
            },
        );
        if let Some(track) = current.clone() {
            let liked = self
                .preferences
                .liked
                .iter()
                .any(|item| item.id == track.id);
            if studio::action(
                &mut info,
                if liked { "♥" } else { "heart-outline" },
                if liked {
                    "Remove from Liked Songs"
                } else {
                    "Like track"
                },
            )
            .clicked()
            {
                self.toggle_liked(track);
            }
        }
        let buttons = egui::Rect::from_center_size(
            egui::pos2(center.center().x, center.top() + 25.0),
            egui::vec2(222.0, 46.0),
        );
        let mut controls = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(buttons)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        if studio::transport_icon(
            &mut controls,
            "shuffle",
            if self.preferences.shuffle {
                "Disable shuffle"
            } else {
                "Enable shuffle"
            },
            36.0,
            true,
            self.preferences.shuffle,
            false,
        ) {
            self.preferences.shuffle = !self.preferences.shuffle;
        }
        let previous = studio::transport_icon(
            &mut controls,
            "previous",
            "Previous track",
            36.0,
            self.active || !self.played.is_empty(),
            false,
            false,
        );
        let toggle = studio::play_button(
            &mut controls,
            p,
            46.0,
            playing,
            self.current.is_some(),
            true,
        );
        let next = studio::transport_icon(
            &mut controls,
            "next",
            "Next track",
            36.0,
            !self.queue.is_empty(),
            false,
            false,
        );
        let repeat_icon = if self.preferences.repeat == Repeat::One {
            "repeat-one"
        } else {
            "repeat"
        };
        if studio::transport_icon(
            &mut controls,
            repeat_icon,
            self.preferences.repeat.label(),
            36.0,
            true,
            self.preferences.repeat != Repeat::Off,
            false,
        ) {
            self.preferences.repeat = self.preferences.repeat.next();
        }
        ui.painter().text(
            egui::pos2(center.center().x, center.bottom() - 9.0),
            egui::Align2::CENTER_CENTER,
            format!("{} / {}", format_time(position), format_time(duration)),
            egui::FontId::proportional(12.0),
            p.muted,
        );
        let mut tools = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(right)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        if studio::transport_icon(
            &mut tools,
            "info",
            "Now playing panel",
            32.0,
            true,
            self.preferences.show_now_playing && !self.queue_open,
            true,
        ) {
            self.preferences.show_now_playing =
                self.queue_open || !self.preferences.show_now_playing;
            self.queue_open = false;
        }
        if studio::transport_icon(
            &mut tools,
            "queue",
            "Queue",
            32.0,
            true,
            self.queue_open,
            false,
        ) {
            self.queue_open = !self.queue_open;
        }
        if studio::transport_icon(
            &mut tools,
            "lyrics",
            if self.lyrics_activity.is_some() {
                "Hide lyrics"
            } else {
                "Lyrics"
            },
            32.0,
            self.current.is_some(),
            self.lyrics_activity.is_some(),
            true,
        ) {
            self.lyrics_activity = self.lyrics_activity.is_none().then(Instant::now);
        }
        if right.width() >= 232.0 {
            let downloaded = current.as_ref().is_some_and(|track| {
                self.preferences
                    .downloads
                    .iter()
                    .any(|download| download.track.id == track.id)
            });
            if studio::transport_icon(
                &mut tools,
                "↓",
                if downloaded {
                    "Already downloaded"
                } else {
                    "Download"
                },
                32.0,
                !downloaded && current.is_some() && self.download_job.is_none(),
                downloaded,
                false,
            ) && let Some(track) = current
            {
                self.track_action(TrackAction::Download(track));
            }
        }
        let volume_change = if tools.available_width() >= 88.0 {
            let width = (tools.available_width() - 28.0).clamp(54.0, 86.0);
            studio::transport_slider(
                &mut tools,
                "Volume",
                &mut self.preferences.volume,
                100.0,
                width,
                false,
            )
        } else {
            false
        };
        let muting = studio::transport_icon(
            &mut tools,
            if self.preferences.muted {
                "mute"
            } else {
                "volume"
            },
            if self.preferences.muted {
                "Unmute"
            } else {
                "Mute"
            },
            24.0,
            true,
            self.preferences.muted,
            false,
        );
        if muting {
            self.preferences.muted = !self.preferences.muted;
        }
        let stop = if right.width() >= 310.0 {
            studio::transport_icon(&mut tools, "■", "Stop", 24.0, self.active, false, false)
        } else {
            false
        };
        if let Some(player) = &self.player {
            if volume_change
                && let Err(error) =
                    player.command(&["set", "volume", &self.preferences.volume.to_string()])
            {
                self.playback_status = error;
            }
            if muting
                && let Err(error) = player.command(&[
                    "set",
                    "mute",
                    if self.preferences.muted { "yes" } else { "no" },
                ])
            {
                self.playback_status = error;
            }
        }
        if seek {
            self.seek(position);
        }
        if toggle {
            self.toggle_playback();
        }
        if stop {
            self.stop_playback();
        }
        if previous {
            self.play_previous();
        }
        if next {
            self.play_next();
        }
    }

    fn toggle_liked(&mut self, track: Track) {
        if let Some(index) = self
            .preferences
            .liked
            .iter()
            .position(|liked| liked.id == track.id)
        {
            self.preferences.liked.remove(index);
        } else {
            self.preferences.liked.push(track);
        }
    }
}

impl eframe::App for Desktop {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, "preferences", &self.preferences);
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.update_theme(ctx);
        self.preferences.visualizer.normalize();
        let accent = self.theme.accent();
        self.visualizer.update(
            ctx,
            self.preferences.visualizer,
            [accent.r(), accent.g(), accent.b()],
            ctx.input(|input| input.viewport().fullscreen.unwrap_or(false)),
        );
        let p = theme::palette(ctx);
        self.update_playback();
        self.update_cache(ctx);
        self.update_download();
        if self.download_job.is_some() || !self.download_queue.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::Q)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if let Some((track_id, receiver)) = &self.lyrics_pending {
            let result = match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(lyrics::LookupError::Unavailable))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                if self
                    .lyrics_track()
                    .is_some_and(|track| track.id == *track_id)
                    && (result.is_ok() || !self.lyrics.as_ref().is_some_and(Result::is_ok))
                {
                    self.lyrics = Some(result);
                }
                self.lyrics_pending = None;
            }
        }
        let wallpaper_settings = self.preferences.wallpaper_lyrics;
        if wallpaper_settings.enabled || self.lyrics_activity.is_some() {
            self.load_lyrics(ctx);
        }
        if self.lyrics_activity.is_some()
            && self.active
            && self
                .player
                .as_ref()
                .and_then(|player| player.flag(c"pause"))
                != Some(true)
        {
            ctx.request_repaint_after(Duration::from_millis(32));
        }
        let cue = match (&self.lyrics, &self.player) {
            (Some(Ok(lyrics::Lyrics::Synced(lines))), Some(player))
                if wallpaper_settings.enabled && self.active =>
            {
                Some(wallpaper_lyrics::Cue::new(
                    lines.clone(),
                    player.position_reader(),
                    self.lyrics_offset,
                    [accent.r(), accent.g(), accent.b()],
                ))
            }
            _ => None,
        };
        self.wallpaper_lyrics
            .update(ctx, &mut self.preferences.wallpaper_lyrics, cue);
        if let Some(path) = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .find_map(|file| file.path.clone())
        }) {
            self.open_local(path);
        }
        if let Some(request) = &self.filter_request {
            match request.try_recv() {
                Ok(result) => {
                    self.filtered_results = Some(result);
                    self.filter_request = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.filtered_results =
                        Some(Err("The filtered search ended unexpectedly.".into()));
                    self.filter_request = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(request) = &self.supplemental_songs {
            match request.try_recv() {
                Ok(result) => {
                    self.supplemental_songs = None;
                    if let Ok(sections) = result {
                        let mut known = self
                            .sections
                            .iter()
                            .flat_map(|section| &section.items)
                            .filter_map(|item| match item {
                                Item::Song(track) => Some(track.id.clone()),
                                _ => None,
                            })
                            .collect::<std::collections::HashSet<_>>();
                        let items: Vec<_> = sections.into_iter().flat_map(|section| section.items)
                            .filter(|item| matches!(item, Item::Song(track) if known.insert(track.id.clone()))).collect();
                        if !items.is_empty() {
                            self.sections.push(Section {
                                title: "Songs".into(),
                                items,
                            });
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.supplemental_songs = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(pending) = &self.pending {
            match pending.try_recv() {
                Ok(result) => {
                    match result {
                        Ok(CatalogContent::Tracks(tracks)) => self.results = Ok(tracks),
                        Ok(CatalogContent::Home(tracks, sections)) => {
                            self.results = Ok(tracks);
                            self.sections = sections;
                        }
                        Ok(CatalogContent::Sections(sections)) => {
                            self.sections = sections;
                            self.results = Ok(Vec::new());
                            if self.sections.len() == 1
                                && let Page::Search(query) = &self.page
                            {
                                let query = query.clone();
                                let agent = self.agent.clone();
                                let ctx = ctx.clone();
                                let (send, receive) = mpsc::channel();
                                self.supplemental_songs = Some(receive);
                                std::thread::spawn(move || {
                                    let _ = send.send(catalog::search_category(
                                        &agent,
                                        &query,
                                        Category::Song,
                                    ));
                                    ctx.request_repaint();
                                });
                            }
                        }
                        Err(error) => self.results = Err(error),
                    }
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.results = Err("The catalog request ended unexpectedly.".into());
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(login) = &self.login {
            match login.try_recv() {
                Ok(Ok(account)) => {
                    self.account = Some(Arc::new(account));
                    self.login = None;
                }
                Ok(Err(error)) => {
                    self.login_error = Some(error);
                    self.login = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.login_error = Some("Sign-in stopped unexpectedly.".into());
                    self.login = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        self.keyboard(ctx);
        self.media_shortcuts();
        let immersive = if let Some(last_activity) = &mut self.lyrics_activity {
            if ctx.input(|input| {
                input.pointer.delta() != egui::Vec2::ZERO || input.pointer.any_pressed()
            }) {
                *last_activity = Instant::now();
            }
            let timeout = Duration::from_secs(20);
            if last_activity.elapsed() < timeout {
                ctx.request_repaint_after(timeout.saturating_sub(last_activity.elapsed()));
                false
            } else {
                true
            }
        } else {
            false
        };
        if !immersive {
            self.top_bar(ctx);
        }
        if let Some(error) = self.login_error.clone() {
            egui::Window::new("YouTube sign-in")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(error);
                    if ui.button("Close").clicked() {
                        self.login_error = None;
                    }
                });
        }
        if !immersive && (self.current.is_some() || !self.playback_status.is_empty()) {
            egui::TopBottomPanel::bottom("playback")
                .frame(studio::panel(p.container, 14, 0))
                .show(ctx, |ui| {
                    studio::rule(ui);
                    self.player_bar(ui);
                });
        }

        if !immersive {
            self.sidebar(ctx);
            if !self.queue_open {
                self.now_playing_panel(ctx);
            }
        }
        if self.queue_open {
            self.queue_panel(ctx);
        }

        if self.preferences.floating_player {
            ctx.show_viewport_immediate(
                egui::ViewportId::from_hash_of("floating-player"),
                egui::ViewportBuilder::default()
                    .with_title("Metrolist player")
                    .with_inner_size([440.0, 160.0])
                    .with_resizable(false)
                    .with_decorations(false)
                    .with_transparent(true)
                    .with_always_on_top(),
                |ctx, class| {
                    let close = ctx.input(|input| input.viewport().close_requested());
                    if close {
                        self.preferences.floating_player = false;
                    } else if class == egui::ViewportClass::Embedded {
                        egui::Window::new("Metrolist player").show(ctx, |ui| self.player_bar(ui));
                    } else {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(ctx, |ui| self.floating_card(ui));
                    }
                },
            );
        }

        if self.lyrics_activity.is_some() {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| self.lyrics_page(ui));
            self.playlist_dialog(ctx);
            return;
        }
        egui::CentralPanel::default()
            .frame(studio::panel(p.background, 24, 24))
            .show(ctx, |ui| {
                let title = match &self.page {
                    Page::Home => "Listen now".into(),
                    Page::Liked => "Liked songs".into(),
                    Page::Local => "Local music".into(),
                    Page::Downloads => "Downloads".into(),
                    Page::Cached => "Cached".into(),
                    Page::LocalPlaylist(_) => "Playlist".into(),
                    Page::Settings => "Settings".into(),
                    Page::Search(query) if query.is_empty() => "Search".into(),
                    Page::Search(query) => format!("Results for \"{query}\""),
                    Page::Playlist { title, .. } | Page::Browse { title, .. } => title.clone(),
                };
                if let Page::LocalPlaylist(id) = &self.page
                    && let Some(playlist) = self
                        .preferences
                        .local_playlists
                        .iter()
                        .find(|playlist| &playlist.id == id)
                        .cloned()
                {
                    self.local_playlist_header(ui, &playlist);
                    self.local_playlist_tracks(ui, &playlist);
                    return;
                } else {
                    studio::heading(
                        ui,
                        title,
                        if matches!(self.page, Page::Home | Page::Settings) {
                            32.0
                        } else {
                            24.0
                        },
                    );
                    ui.add_space(18.0);
                }
                if matches!(self.page, Page::Home) {
                    egui::ScrollArea::vertical()
                        .id_salt("home-content")
                        .show(ui, |ui| {
                            self.home_intro(ui);
                            if self.pending.is_some() {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label("Loading your mix…");
                                });
                            } else if let Err(error) = &self.results {
                                ui.label(error);
                                if ui.button("Retry").clicked() {
                                    self.load(ctx, Page::Home);
                                }
                            } else if self.sections.is_empty()
                                && self.results.as_ref().is_ok_and(|tracks| tracks.is_empty())
                            {
                                ui.label("No playable tracks found.");
                                if ui.button("Refresh Home").clicked() {
                                    self.load(ctx, Page::Home);
                                }
                            } else {
                                self.home_mix(ui);
                            }
                        });
                    return;
                }
                if matches!(&self.page, Page::Search(query) if query.is_empty()) {
                    self.search_history(ui);
                    return;
                }
                if matches!(self.page, Page::Search(_) | Page::Browse { .. }) {
                    self.catalog_view(ui);
                    return;
                }
                if matches!(self.page, Page::Downloads) {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} downloaded tracks",
                                self.preferences.downloads.len()
                            ))
                            .color(p.muted),
                        );
                        if ui.button("Local music").clicked() {
                            self.navigate(ctx, Page::Local);
                        }
                    });
                    if let Some(status) = &self.library_status {
                        ui.label(status);
                    }
                    if self.download_job.is_some() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Downloading audio…");
                        });
                    }
                }
                if matches!(self.page, Page::Local) {
                    self.local_music(ui);
                    self.local_input(ui);
                    return;
                }
                if matches!(self.page, Page::Settings) {
                    egui::ScrollArea::vertical()
                        .id_salt("studio-settings")
                        .show(ui, |ui| {
                            studio::eyebrow(ui, "ACCOUNT");
                            studio::settings_card(ui, 0, 1, |ui| {
                                ui.set_min_width(ui.available_width());
                                if let Some(account) = &self.account {
                                    studio::heading(ui, account.name.clone(), 16.0);
                                    ui.label(
                                        RichText::new(
                                            "YouTube playlists · Connected for this session",
                                        )
                                        .color(p.muted),
                                    );
                                    if ui.button("Sign out").clicked() {
                                        self.account = None;
                                        self.history
                                            .retain(|page| !matches!(page, Page::Playlist { .. }));
                                        self.forward
                                            .retain(|page| !matches!(page, Page::Playlist { .. }));
                                    }
                                } else {
                                    studio::heading(ui, "Not signed in", 16.0);
                                    ui.label(
                                        RichText::new(
                                            "Sign in to access your library and playlists",
                                        )
                                        .color(p.muted),
                                    );
                                    if self.login.is_some() {
                                        ui.spinner();
                                    } else if ui.button("Sign in with Google").clicked() {
                                        self.sign_in(ctx);
                                    }
                                }
                                if let Some(error) = &self.login_error {
                                    ui.label(error);
                                }
                            });
                            ui.add_space(16.0);
                            studio::eyebrow(ui, "DESKTOP PLAYBACK WIDGETS");
                            studio::settings_card(ui, 0, 1, |ui| {
                                studio::settings_row(ui, "♫", "Floating music player", "", |ui| {
                                    studio::switch(
                                        ui,
                                        "Floating music player",
                                        &mut self.preferences.floating_player,
                                    )
                                });
                            });
                            let lyrics_settings = &mut self.preferences.wallpaper_lyrics;
                            studio::settings_card(ui, 0, 1, |ui| {
                                studio::settings_row(
                                    ui,
                                    "♫",
                                    "Wallpaper lyrics",
                                    "Synced to Metrolist playback",
                                    |ui| {
                                        studio::switch(
                                            ui,
                                            "Wallpaper lyrics",
                                            &mut lyrics_settings.enabled,
                                        );
                                    },
                                );
                                if let Some(status) = &self.wallpaper_lyrics.status {
                                    ui.label(RichText::new(status).color(p.muted));
                                }
                                #[cfg(target_os = "linux")]
                                {
                                    if ui.button("Import End-4 lyrics settings").clicked() {
                                        self.wallpaper_lyrics_import = Some(
                                            lyrics_settings.import_end4().err().unwrap_or_else(
                                                || "End-4 lyrics settings imported.".into(),
                                            ),
                                        );
                                    }
                                    if let Some(status) = &self.wallpaper_lyrics_import {
                                        ui.label(RichText::new(status).color(p.muted));
                                    }
                                }
                                if lyrics_settings.enabled {
                                    wallpaper_lyrics::position_preview(ui, lyrics_settings);
                                }
                            });
                            let settings = &mut self.preferences.visualizer;
                            studio::settings_card(ui, 0, 1, |ui| {
                                studio::settings_row(
                                    ui,
                                    "≋",
                                    "CAVA wallpaper visualizer",
                                    "Uses the default audio output",
                                    |ui| {
                                        studio::switch(
                                            ui,
                                            "CAVA wallpaper visualizer",
                                            &mut settings.enabled,
                                        );
                                    },
                                );
                                if let Some(status) = &self.visualizer.status {
                                    ui.label(RichText::new(status).color(p.muted));
                                }
                                #[cfg(target_os = "linux")]
                                {
                                    if ui.button("Import End-4 visualizer settings").clicked() {
                                        self.visualizer_import =
                                            Some(settings.import_end4().err().unwrap_or_else(
                                                || "End-4 visualizer settings imported.".into(),
                                            ));
                                    }
                                    if let Some(status) = &self.visualizer_import {
                                        ui.label(RichText::new(status).color(p.muted));
                                    }
                                }
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    ui.selectable_value(&mut settings.wave, false, "Bars");
                                    ui.selectable_value(&mut settings.wave, true, "Wave");
                                });
                                ui.add(
                                    egui::Slider::new(&mut settings.height, 40..=480)
                                        .suffix(" px")
                                        .text("Height"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut settings.width, 3..=50)
                                        .suffix(" px")
                                        .text("Bar width"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut settings.spacing, 0..=12)
                                        .suffix(" px")
                                        .text("Bar spacing"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut settings.opacity, 0..=100)
                                        .suffix("%")
                                        .text("Opacity"),
                                );
                                ui.checkbox(
                                    &mut settings.hide_fullscreen,
                                    "Hide in Metrolist fullscreen",
                                );
                            });
                            ui.add_space(16.0);
                            self.appearance(ui);
                            ui.add_space(14.0);
                            studio::eyebrow(ui, "AUDIO CACHE");
                            let previous_limit = self.preferences.cache_limit_mib;
                            studio::settings_card(ui, 0, 1, |ui| {
                                let summary = format!(
                                    "{} tracks cached by Metrolist Rust",
                                    self.native_cache.len()
                                );
                                studio::settings_row(
                                    ui,
                                    "↻",
                                    "Cache size limit",
                                    &summary,
                                    |ui| {
                                        let label = if previous_limit == 0 {
                                            "Disabled".into()
                                        } else {
                                            format!("{previous_limit} MB")
                                        };
                                        egui::ComboBox::from_id_salt("audio-cache-limit")
                                            .selected_text(label)
                                            .show_ui(ui, |ui| {
                                                for limit in cache::LIMITS_MIB {
                                                    let label = if limit == 0 {
                                                        "Disabled".into()
                                                    } else {
                                                        format!("{limit} MB")
                                                    };
                                                    ui.selectable_value(
                                                        &mut self.preferences.cache_limit_mib,
                                                        limit,
                                                        label,
                                                    );
                                                }
                                            });
                                    },
                                );
                            });
                            if previous_limit != self.preferences.cache_limit_mib {
                                self.refresh_native_cache();
                            }

                            ui.add_space(14.0);
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.preferences.volume, 0.0..=100.0)
                                        .text("Volume"),
                                )
                                .changed()
                                && let Some(player) = &self.player
                                && let Err(error) = player.command(&[
                                    "set",
                                    "volume",
                                    &self.preferences.volume.to_string(),
                                ])
                            {
                                self.playback_status = error;
                            }
                        });
                    return;
                }
                if self.pending.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Loading music…");
                    });
                    return;
                }
                let downloaded;
                let tracks = match &self.page {
                    Page::Downloads | Page::Cached => {
                        downloaded = if matches!(self.page, Page::Downloads) {
                            self.preferences
                                .downloads
                                .iter()
                                .map(|entry| entry.track.clone())
                                .collect::<Vec<_>>()
                        } else {
                            let mut seen = std::collections::HashSet::new();
                            self.native_cache
                                .iter()
                                .chain(&self.imported_cache)
                                .filter(|entry| seen.insert(entry.track.id.as_str()))
                                .map(|entry| entry.track.clone())
                                .collect()
                        };
                        downloaded.as_slice()
                    }
                    Page::Liked => self.preferences.liked.as_slice(),
                    _ => match &self.results {
                        Ok(tracks) => tracks,
                        Err(error) => {
                            ui.label(error);
                            if ui.button("Retry").clicked() {
                                self.load(ctx, self.page.clone());
                            }
                            return;
                        }
                    },
                };
                if tracks.is_empty() {
                    ui.label(match self.page {
                        Page::Liked => "Like a track to save it here.",
                        Page::Downloads => "Download a track to listen offline.",
                        Page::Cached => "No cached tracks found.",
                        _ => "No playable tracks found.",
                    });
                    return;
                }

                enum Action {
                    TrackMenu(TrackAction),
                    Play(usize),
                    Enqueue(Track),
                    Like(Track),
                }

                let mut action = None;
                let liked_page = matches!(self.page, Page::Liked);
                egui::ScrollArea::vertical()
                    .id_salt(self.page.scroll_id())
                    .auto_shrink([false, false])
                    .show_rows(ui, 48.0, tracks.len(), |ui, range| {
                        for index in range {
                            let track = &tracks[index];
                            let (mut row, response) = studio::clickable_row(ui, 48.0, &track.title);
                            if response.clicked() {
                                action = Some(Action::Play(index));
                            }
                            {
                                let ui = &mut row;
                                let (cover, _) = ui.allocate_exact_size(
                                    egui::vec2(42.0, 42.0),
                                    egui::Sense::hover(),
                                );
                                let texture = self.thumbnails.thumbnail(
                                    ui,
                                    cover,
                                    track.cover_url().as_deref(),
                                );
                                if let Some(texture) = texture {
                                    studio::rounded_artwork(ui, cover, texture, 6);
                                } else {
                                    ui.painter().rect_filled(cover, 6, p.high);
                                }
                                if response.hovered() || texture.is_none() {
                                    if response.hovered() && texture.is_some() {
                                        ui.painter().rect_filled(
                                            cover,
                                            6,
                                            egui::Color32::from_black_alpha(135),
                                        );
                                    }
                                    studio::icon(ui.painter(), cover.center(), "▶", p.text);
                                }
                                ui.add_space(4.0);
                                let label_width = (ui.available_width() - 130.0).max(20.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(label_width, 40.0),
                                    egui::Layout::top_down(egui::Align::LEFT),
                                    |ui| {
                                        ui.set_width(label_width);
                                        ui.add(
                                            egui::Label::new(RichText::new(&track.title).strong())
                                                .truncate(),
                                        );
                                        if !track.artist.is_empty() {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&track.artist).color(p.muted),
                                                )
                                                .truncate(),
                                            );
                                        }
                                    },
                                );
                                if studio::action(ui, "≡", "Add to end of queue").clicked() {
                                    action = Some(Action::Enqueue(track.clone()));
                                }
                                let liked = liked_page
                                    || self
                                        .preferences
                                        .liked
                                        .iter()
                                        .any(|liked| liked.id == track.id);
                                if studio::action(
                                    ui,
                                    if liked { "♥" } else { "+" },
                                    if liked {
                                        "Remove from Liked Songs"
                                    } else {
                                        "Like track"
                                    },
                                )
                                .clicked()
                                {
                                    action = Some(Action::Like(track.clone()));
                                }
                                if let Some(choice) = track_menu(
                                    ui,
                                    track,
                                    &self.preferences,
                                    &self.page,
                                    self.download_job.is_some(),
                                ) {
                                    action = Some(Action::TrackMenu(choice));
                                }
                            }
                        }
                    });
                match action {
                    Some(Action::TrackMenu(action)) => self.track_action(action),
                    Some(Action::Play(index)) => {
                        if matches!(self.page, Page::Playlist { .. }) {
                            let playlist = tracks.to_vec();
                            self.play_collection_at(&playlist, index);
                        } else if let Some(track) = tracks.get(index) {
                            self.play_track(track.clone());
                        }
                    }
                    Some(Action::Enqueue(track)) => self.queue.push_back(track),
                    Some(Action::Like(track)) => self.toggle_liked(track),
                    None => {}
                }
            });
        self.playlist_dialog(ctx);
    }
}

fn track_menu(
    ui: &mut egui::Ui,
    track: &Track,
    preferences: &Preferences,
    page: &Page,
    downloading: bool,
) -> Option<TrackAction> {
    let mut action = None;
    ui.menu_button("...", |ui| {
        if ui.button("Add to playlist").clicked() {
            action = Some(TrackAction::AddToPlaylist(track.clone()));
            ui.close();
        }
        if let Page::LocalPlaylist(id) = page
            && ui.button("Remove from playlist").clicked()
        {
            action = Some(TrackAction::RemoveFromPlaylist(
                id.clone(),
                track.id.clone(),
            ));
            ui.close();
        }
        if !preferences
            .downloads
            .iter()
            .any(|item| item.track.id == track.id)
            && ui
                .add_enabled(!downloading, egui::Button::new("Download"))
                .clicked()
        {
            action = Some(TrackAction::Download(track.clone()));
            ui.close();
        }
    });
    action
}

impl Page {
    fn scroll_id(&self) -> (&str, &str) {
        match self {
            Self::Home => ("home", ""),
            Self::Search(query) => ("search", query),
            Self::Liked => ("liked", ""),
            Self::Local => ("local", ""),
            Self::Downloads => ("downloads", ""),
            Self::Cached => ("cached", ""),
            Self::LocalPlaylist(id) => ("local-playlist", id),
            Self::Settings => ("settings", ""),
            Self::Playlist { id, .. } => ("playlist", id),
            Self::Browse { id, .. } => ("browse", id),
        }
    }
}

fn take_playback_space(events: &mut Vec<egui::Event>) -> usize {
    let mut presses = 0;
    events.retain(|event| match event {
        egui::Event::Key {
            key: egui::Key::Space,
            pressed: true,
            ..
        } => {
            presses += 1;
            false
        }
        egui::Event::Text(text) if text == " " => false,
        _ => true,
    });
    presses
}

#[cfg(test)]
#[test]
fn space_with_modifiers_is_a_playback_press_outside_editors() {
    let mut events = vec![
        egui::Event::Key {
            key: egui::Key::Space,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        },
        egui::Event::Text(" ".into()),
        egui::Event::Text("keep".into()),
    ];
    assert_eq!(take_playback_space(&mut events), 1);
    assert_eq!(events, [egui::Event::Text("keep".into())]);
}

fn format_time(time: f64) -> String {
    let seconds = time.max(0.0) as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn main() -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_app_id(library::APP_ID)
        .with_inner_size([980.0, 660.0])
        .with_min_inner_size([610.0, 380.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!(
        "../../desktop/src/jvmMain/resources/icon.png"
    )) {
        viewport = viewport.with_icon(icon);
    }
    // On Wayland, EGL's synchronous swap interval can wait indefinitely for a
    // hidden surface. Winit already schedules redraws through compositor callbacks.
    let on_wayland = cfg!(target_os = "linux")
        && ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
            .iter()
            .any(|key| std::env::var_os(key).is_some_and(|value| !value.is_empty()));
    eframe::run_native(
        "Metrolist",
        eframe::NativeOptions {
            viewport,
            vsync: !on_wayland,
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(Desktop::new(cc)))),
    )
}
