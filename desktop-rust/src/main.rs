#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod account;
mod cache;
mod catalog;
mod library;
mod lyrics;
mod player;
mod search_rank;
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
    autoplay: bool,
    repeat: Repeat,
    show_now_playing: bool,
    pure_black: bool,
    dynamic_color: bool,
    fallback_color: u32,
    color_scheme: theme::Scheme,
    album_color: usize,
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
            autoplay: true,
            repeat: Repeat::Off,
            show_now_playing: false,
            pure_black: true,
            dynamic_color: true,
            fallback_color: theme::DEFAULT_SEED,
            color_scheme: theme::Scheme::Auto,
            album_color: 0,
        }
    }
}

type CoverImport = Result<Option<library::PlaylistCover>, String>;

#[derive(Default)]
struct PlaylistEditor {
    id: Option<String>,
    name: String,
    request_focus: bool,
    initial_track: Option<Track>,
    cover: Option<library::PlaylistCover>,
    cover_job: Option<Receiver<CoverImport>>,
    cover_error: Option<String>,
}

impl PlaylistEditor {
    fn choose_cover(&mut self, ctx: &egui::Context, path: Option<PathBuf>) {
        if self.cover_job.is_some() {
            return;
        }
        let (send, receiver) = mpsc::channel();
        self.cover_job = Some(receiver);
        self.cover_error = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let path = path.or_else(|| {
                rfd::FileDialog::new()
                    .set_title("Choose playlist cover")
                    .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                    .pick_file()
            });
            let result = path
                .as_deref()
                .map(library::PlaylistCover::import)
                .transpose();
            let _ = send.send(result);
            ctx.request_repaint();
        });
    }

    fn poll_cover(&mut self) {
        let Some(job) = &self.cover_job else { return };
        match job.try_recv() {
            Ok(Ok(cover)) => {
                if cover.is_some() {
                    self.cover = cover;
                }
            }
            Ok(Err(error)) => self.cover_error = Some(error),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.cover_error = Some("Couldn’t load the cover.".into())
            }
            Err(mpsc::TryRecvError::Empty) => return,
        }
        self.cover_job = None;
    }
}

#[derive(Default)]
struct PlaylistArtwork {
    images: std::collections::HashMap<String, egui::TextureHandle>,
}

impl PlaylistArtwork {
    fn for_cover(
        &mut self,
        ctx: &egui::Context,
        cover: Option<&library::PlaylistCover>,
    ) -> (&'static str, Option<&egui::TextureHandle>) {
        match cover {
            Some(library::PlaylistCover::Icon(icon)) => (icon.appearance().0, None),
            Some(library::PlaylistCover::Image { key, data }) => {
                if !self.images.contains_key(key) {
                    if self.images.len() >= 64 {
                        self.images.clear();
                    }
                    if let Some(pixels) = library::PlaylistCover::pixels(data) {
                        self.images.insert(
                            key.clone(),
                            ctx.load_texture(
                                "playlist cover",
                                pixels,
                                egui::TextureOptions::LINEAR,
                            ),
                        );
                    }
                }
                ("note", self.images.get(key))
            }
            None => ("note", None),
        }
    }

    fn paint(&mut self, ui: &egui::Ui, rect: egui::Rect, cover: Option<&library::PlaylistCover>) {
        let (glyph, image) = self.for_cover(ui.ctx(), cover);
        if let Some(image) = image {
            studio::rounded_artwork(ui, rect, image, 8);
        } else {
            let p = theme::palette(ui.ctx());
            ui.painter().rect_filled(rect, 8, p.selected);
            studio::icon(ui.painter(), rect.center(), glyph, p.primary);
        }
    }
}

enum TrackAction {
    Enqueue(Track),
    Undownload(String),
    RemoveLiked(String),
    AddToPlaylist(Track),
    Download(Track),
    RemoveFromPlaylist(String, String),
}

struct QueuedTrack {
    track: Track,
    explicit: bool,
}

#[derive(Default)]
struct Radio {
    requested: bool,
    pending: Option<Receiver<Result<Vec<Track>, String>>>,
    tracks: VecDeque<Track>,
    advance: bool,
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
    playlist_artwork: PlaylistArtwork,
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
    published_media_duration: Option<Duration>,
    published_media_progress_at: Instant,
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
    playlist_picker: Option<Track>,
    playlist_delete: Option<(String, String)>,
    download_queue: VecDeque<Track>,
    download_job: Option<Receiver<Result<library::Download, String>>>,
    downloading_track: Option<String>,
    library_status: Option<String>,
    preferences: Preferences,
    queue: VecDeque<QueuedTrack>,
    radio: Radio,
    shuffle_seed: u64,
    search_playback: bool,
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
            playlist_artwork: PlaylistArtwork::default(),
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
                preferences.color_scheme.variant(None),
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
            published_media_duration: None,
            published_media_progress_at: Instant::now(),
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
            downloading_track: None,
            library_status: None,
            preferences,
            queue: VecDeque::new(),
            radio: Radio::default(),
            shuffle_seed: 0,
            search_playback: false,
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

    fn search_history_ids(&self) -> std::collections::HashSet<String> {
        self.played
            .iter()
            .chain(&self.preferences.recent_searches)
            .chain(&self.current_track)
            .map(|track| track.id.clone())
            .collect()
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
        let familiar = if matches!(page, Page::Search(_)) {
            self.search_history_ids()
        } else {
            Default::default()
        };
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
                Page::Search(query) => catalog::search(&agent, &query).map(|mut sections| {
                    search_rank::rank(&mut sections, &query, &familiar, true);
                    CatalogContent::Sections(sections)
                }),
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
        let colors = self
            .active_album_colors()
            .filter(|_| self.preferences.dynamic_color);
        let waiting =
            self.preferences.dynamic_color && colors.is_none() && self.album_art.is_loading();
        let seed = colors
            .and_then(|colors| {
                colors
                    .seeds()
                    .get(self.preferences.album_color)
                    .or_else(|| colors.seeds().first())
                    .copied()
            })
            .unwrap_or_else(|| {
                if waiting {
                    self.theme.target_seed()
                } else {
                    self.preferences.fallback_color
                }
            });
        let scheme = self.preferences.color_scheme;
        let variant = if waiting && scheme == theme::Scheme::Auto {
            self.theme.variant()
        } else {
            scheme.variant(colors.map(|colors| colors.colorfulness))
        };
        self.theme
            .update(ctx, seed, self.preferences.pure_black, variant);
    }

    fn active_album_colors(&self) -> Option<studio::AlbumColors> {
        let artwork = self.current_track.as_ref()?.artwork.as_deref();
        self.album_art
            .colors_for(artwork)
            .or_else(|| self.thumbnails.colors_for(artwork))
    }

    fn appearance(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        studio::eyebrow(ui, "APPEARANCE");
        ui.add_space(3.0);
        studio::settings_card(ui, 0, 4, |ui| {
            studio::settings_row(
                ui,
                "✦",
                "Dynamic color from album art",
                "Use colors from the current song’s artwork",
                |ui| {
                    studio::switch(
                        ui,
                        "Dynamic color from album art",
                        &mut self.preferences.dynamic_color,
                    );
                },
            );
            if self.preferences.dynamic_color
                && let Some(colors) = self.active_album_colors()
                && !colors.seeds().is_empty()
            {
                ui.add_space(8.0);
                ui.label(RichText::new("Album colors").color(p.muted));
                ui.horizontal_wrapped(|ui| {
                    for (index, &seed) in colors.seeds().iter().enumerate() {
                        let selected = index
                            == if self.preferences.album_color < colors.seeds().len() {
                                self.preferences.album_color
                            } else {
                                0
                            };
                        if studio::color_swatch(
                            ui,
                            &format!("Album color {}", index + 1),
                            seed,
                            selected,
                        ) {
                            self.preferences.album_color = index;
                        }
                    }
                });
            }
        });
        studio::settings_card(ui, 1, 4, |ui| {
            studio::settings_row(
                ui,
                "◉",
                "Color scheme",
                "Auto adapts the palette to the artwork’s colorfulness",
                |_| {},
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                for scheme in theme::Scheme::ALL {
                    if studio::settings_chip(
                        ui,
                        scheme.label(),
                        self.preferences.color_scheme == scheme,
                    ) {
                        self.preferences.color_scheme = scheme;
                    }
                }
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Current palette").color(p.muted));
                for (label, color) in [
                    ("Primary", p.primary),
                    ("Secondary", p.secondary),
                    ("Tertiary", p.tertiary),
                    ("Surface", p.container),
                ] {
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(24.0, 17.0), egui::Sense::hover());
                    ui.painter().rect(
                        rect,
                        5,
                        color,
                        egui::Stroke::new(1.0_f32, p.outline_variant),
                        egui::StrokeKind::Inside,
                    );
                    response.on_hover_text(label);
                }
            });
        });
        studio::settings_card(ui, 2, 4, |ui| {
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
                    );
                },
            );
        });
        studio::settings_card(ui, 3, 4, |ui| {
            let subtitle = if self.preferences.dynamic_color {
                "Used when no album colors are available"
            } else {
                "Used for the current theme"
            };
            studio::settings_row(ui, "◉", "Fallback theme color", subtitle, |_| {});
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                for &(label, seed) in theme::SWATCHES {
                    if studio::color_swatch(
                        ui,
                        label,
                        seed,
                        seed == self.preferences.fallback_color,
                    ) {
                        self.preferences.fallback_color = seed;
                    }
                }
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let [r, g, b, _] = theme::rgb(self.preferences.fallback_color).to_array();
                let mut rgb = [r, g, b];
                if ui
                    .color_edit_button_srgb(&mut rgb)
                    .on_hover_text("Choose any color")
                    .changed()
                {
                    self.preferences.fallback_color =
                        u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]);
                }
                ui.label("Custom color");
                ui.label(
                    RichText::new(format!(
                        "#{:06X}",
                        self.preferences.fallback_color & 0xFFFFFF
                    ))
                    .monospace()
                    .color(p.muted),
                );
            });
        });
    }

    fn top_bar(&mut self, ctx: &egui::Context, chrome: f32) {
        let p = theme::palette(ctx);
        egui::TopBottomPanel::top("navigation")
            .exact_height(64.0 * chrome)
            .frame(egui::Frame::new().fill(p.low))
            .show(ctx, |panel| {
                let width = panel.max_rect().width();
                let ui = &mut studio::motion_panel(
                    panel,
                    egui::vec2(width, 64.0),
                    egui::Align2::LEFT_BOTTOM,
                    egui::vec2(12.0, 10.0),
                    chrome,
                );
                ui.horizontal(|ui| {
                    studio::brand(ui);
                    ui.add_space(4.0);
                    if studio::header_button(ui, "‹", "Back", !self.history.is_empty(), false) {
                        self.history_move(ctx, false);
                    }
                    if studio::header_button(ui, "›", "Forward", !self.forward.is_empty(), false)
                    {
                        self.history_move(ctx, true);
                    }
                    ui.add_space(10.0);
                    let search_id = egui::Id::new("global-search");
                    let home = matches!(self.page, Page::Home);
                    if studio::header_button(ui, "⌂", "Home", true, home) {
                        self.query.clear();
                        self.search_due = None;
                        ctx.memory_mut(|memory| memory.surrender_focus(search_id));
                        if !home || self.lyrics_activity.is_some() {
                            self.navigate(ctx, Page::Home);
                        }
                    }
                    let width = (ui.available_width() - 104.0).clamp(140.0, 510.0);
                    let focused = ctx.memory(|memory| memory.has_focus(search_id));
                    let (field, bounds) =
                        ui.allocate_exact_size(egui::vec2(width, 44.0), egui::Sense::hover());
                    let surface = if focused || bounds.contains_pointer() {
                        p.highest
                    } else {
                        p.high
                    };
                    ui.painter().rect(
                        field,
                        13,
                        surface,
                        egui::Stroke::new(
                            1.0_f32,
                            if focused {
                                p.primary
                            } else {
                                p.outline_variant
                            },
                        ),
                        egui::StrokeKind::Inside,
                    );

                    let search_icon = egui::Rect::from_center_size(
                        field.left_center() + egui::vec2(23.0, 0.0),
                        egui::Vec2::splat(32.0),
                    );
                    let icon_response =
                        ui.interact(search_icon, search_id.with("icon"), egui::Sense::click());
                    icon_response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Focus search")
                    });
                    studio::icon(
                        ui.painter(),
                        search_icon.center(),
                        "⌕",
                        if focused { p.primary } else { p.muted },
                    );
                    if icon_response.clicked() {
                        ctx.memory_mut(|memory| memory.request_focus(search_id));
                    }

                    let trailing = egui::Rect::from_center_size(
                        field.right_center() - egui::vec2(30.0, 0.0),
                        egui::vec2(44.0, 26.0),
                    );
                    let edit = egui::Rect::from_min_max(
                        field.min + egui::vec2(43.0, 4.0),
                        egui::pos2(trailing.left() - 8.0, field.bottom() - 4.0),
                    );
                    let response = ui.put(
                        edit,
                        egui::TextEdit::singleline(&mut self.query)
                            .id(search_id)
                            .frame(false)
                            .margin(egui::Margin::ZERO)
                            .vertical_align(egui::Align::Center)
                            .desired_width(edit.width())
                            .font(egui::FontId::proportional(14.0))
                            .char_limit(200)
                            .hint_text(
                                RichText::new("Search songs, artists, albums…").color(p.muted),
                            ),
                    );
                    if response.gained_focus() {
                        self.lyrics_activity = None;
                    }
                    if response.changed() {
                        self.search_due = Some(Instant::now() + Duration::from_millis(320));
                    }
                    if self.query.is_empty() {
                        ui.painter().rect(
                            trailing,
                            6,
                            p.low,
                            egui::Stroke::new(1.0_f32, p.outline_variant),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().text(
                            trailing.center(),
                            egui::Align2::CENTER_CENTER,
                            if cfg!(target_os = "macos") {
                                "⌘ K"
                            } else {
                                "Ctrl K"
                            },
                            egui::FontId::proportional(11.0),
                            p.muted,
                        );
                    } else {
                        let clear =
                            ui.interact(trailing, search_id.with("clear"), egui::Sense::click());
                        clear.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                true,
                                "Clear search",
                            )
                        });
                        if clear.hovered() || clear.has_focus() {
                            ui.painter().rect_filled(trailing, 6, p.low);
                        }
                        studio::icon(ui.painter(), trailing.center(), "×", p.text);
                        if clear.on_hover_text("Clear search").clicked() {
                            self.query.clear();
                            self.navigate(ctx, Page::Search(String::new()));
                            ctx.memory_mut(|memory| memory.request_focus(search_id));
                        }
                    }
                    if response.lost_focus()
                        && ctx.input(|input| input.key_pressed(egui::Key::Enter))
                    {
                        self.search_due = Some(Instant::now());
                    }
                    ctx.data_mut(|data| {
                        data.insert_temp(egui::Id::new("global-search-bounds"), field)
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

    fn sidebar(&mut self, ctx: &egui::Context, chrome: f32) {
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
        let width = ctx.animate_value_with_time(egui::Id::new("library-width"), width, 0.20);
        egui::SidePanel::left("library")
            .exact_width(width * chrome)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.low))
            .show(ctx, |panel| {
                let height = panel.max_rect().height();
                let ui = &mut studio::motion_panel(
                    panel,
                    egui::vec2(width, height),
                    egui::Align2::RIGHT_TOP,
                    egui::vec2(8.0, 8.0),
                    chrome,
                );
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
                ui.add_space(8.0);
                studio::rule(ui);
                ui.add_space(5.0);
                if !compact {
                    ui.horizontal(|ui| {
                        studio::eyebrow(ui, "PLAYLISTS");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if studio::action(ui, "+", "Create playlist").clicked() {
                                self.playlist_editor = Some(PlaylistEditor {
                                    request_focus: true,
                                    ..Default::default()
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
                            let mut selected = None;
                            for playlist in &self.preferences.local_playlists {
                                let route = Page::LocalPlaylist(playlist.id.clone());
                                let (glyph, image) = self
                                    .playlist_artwork
                                    .for_cover(ctx, playlist.cover.as_ref());
                                if studio::playlist_row_with_cover(
                                    ui,
                                    glyph,
                                    &playlist.name,
                                    &format!("Playlist · {} songs", playlist.tracks.len()),
                                    self.page == route,
                                    image,
                                ) {
                                    selected = Some(route);
                                }
                            }
                            if let Some(route) = selected {
                                self.navigate(ctx, route);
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
            Some(Item::Song(track)) => {
                self.play_track(track);
            }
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
        if self.play_track(track.clone()) {
            self.search_playback = true;
            self.queue.retain(|entry| entry.explicit);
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
            let familiar = self.search_history_ids();
            let agent = self.agent.clone();
            let ctx = ctx.clone();
            let (send, receive) = mpsc::channel();
            self.filter_request = Some(receive);
            std::thread::spawn(move || {
                let result =
                    catalog::search_category(&agent, &query, category).map(|mut sections| {
                        search_rank::rank(&mut sections, &query, &familiar, false);
                        sections
                    });
                let _ = send.send(result);
                ctx.request_repaint();
            });
        }
    }

    fn catalog_view(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let is_search = matches!(self.page, Page::Search(_));
        if is_search {
            const FILTERS: [Option<Category>; 5] = [
                None,
                Some(Category::Song),
                Some(Category::Album),
                Some(Category::Artist),
                Some(Category::Playlist),
            ];
            let width = ((ui.available_width() - 32.0) / FILTERS.len() as f32).clamp(76.0, 94.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                for category in FILTERS {
                    let selected = self.search_category == category;
                    let label = category.map_or("All", Category::label);
                    let tint = if selected { p.on_selected } else { p.text };
                    let caption = RichText::new(label).size(13.0).strong().color(tint);
                    let button = egui::Button::new(caption)
                        .selected(selected)
                        .fill(if selected { p.selected } else { p.high })
                        .stroke(egui::Stroke::NONE)
                        .corner_radius(10);
                    if ui.add_sized([width, 34.0], button).clicked() {
                        self.select_search_category(ui.ctx(), category);
                    }
                }
            });
            ui.add_space(16.0);
            studio::rule(ui);
            ui.add_space(12.0);
        }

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
            TrackControl(TrackAction),
            Open(Item),
        }
        let columns = TrackColumns::new(ui.available_width());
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
                            let width = if matches!(item, Item::Song(_)) {
                                columns.title_width(ui)
                            } else {
                                (ui.available_width() - 44.0).max(20.0)
                            };
                            ui.allocate_ui_with_layout(
                                egui::vec2(width, 40.0),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    ui.set_width(width);
                                    ui.add(
                                        egui::Label::new(RichText::new(title).strong()).truncate(),
                                    );
                                    let detail = if let Item::Song(track) = item {
                                        track.artist.as_str()
                                    } else if detail.is_empty() {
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
                                columns.album(ui, track);
                                columns.duration(ui, track);
                                if let Some(choice) = track_controls(
                                    ui,
                                    track,
                                    &self.preferences,
                                    &self.page,
                                    self.download_job.is_some(),
                                ) {
                                    selected = Some(Action::TrackControl(choice));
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
            Some(Action::TrackControl(action)) => self.track_action(action),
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
            None => {}
        }
    }

    fn play_collection_at(&mut self, tracks: &[Track], index: usize) {
        if let Some((track, following)) =
            tracks.get(index..).and_then(|tracks| tracks.split_first())
            && self.start_track(track.clone())
        {
            self.played = tracks[..index].to_vec();
            self.queue = following
                .iter()
                .cloned()
                .map(|track| QueuedTrack {
                    track,
                    explicit: false,
                })
                .collect();
        }
    }

    fn local_playlist_header(&mut self, ui: &mut egui::Ui, playlist: &library::Playlist) {
        let p = theme::palette(ui.ctx());
        let has_songs = !playlist.tracks.is_empty();
        ui.horizontal(|ui| {
            let (cover, _) = ui.allocate_exact_size(egui::Vec2::splat(104.0), egui::Sense::hover());
            if playlist.cover.is_some() {
                self.playlist_artwork
                    .paint(ui, cover, playlist.cover.as_ref());
            } else {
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
                        let offset =
                            egui::vec2((index % 2) as f32 * 52.0, (index / 2) as f32 * 52.0);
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
            if studio::playlist_toolbar_button(ui, "Edit", "edit", true, false)
                .on_hover_text("Edit playlist name and cover")
                .clicked()
            {
                self.playlist_editor = Some(PlaylistEditor {
                    id: Some(playlist.id.clone()),
                    name: playlist.name.clone(),
                    request_focus: true,
                    cover: playlist.cover.clone(),
                    ..Default::default()
                });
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
        let route = Page::LocalPlaylist(playlist.id.clone());
        let columns = TrackColumns::new(ui.available_width());
        columns.header(ui, 91.0, 8.0);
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
                        let buttons_width = TrackColumns::controls_width(ui);
                        ui.allocate_ui_with_layout(
                            egui::vec2(buttons_width, 28.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                if let Some(choice) = track_controls(
                                    ui,
                                    track,
                                    &self.preferences,
                                    &route,
                                    self.download_job.is_some(),
                                ) {
                                    action = Some(choice);
                                }
                            },
                        );
                        columns.duration(ui, track);
                        columns.album(ui, track);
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
                }
            });
        if let Some(action) = action {
            self.track_action(action);
        } else if let Some(index) = play {
            self.play_collection_at(&playlist.tracks, index);
        }
    }

    fn create_playlist(
        &mut self,
        name: String,
        track: Option<Track>,
        cover: Option<library::PlaylistCover>,
    ) -> Option<String> {
        match library::id() {
            Ok(id) => {
                self.preferences.local_playlists.insert(
                    0,
                    library::Playlist {
                        id: id.clone(),
                        name,
                        tracks: track.into_iter().collect(),
                        cover,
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
            editor.poll_cover();
            let create = editor.id.is_none();
            let mut confirm = false;
            let modal = egui::Modal::new(egui::Id::new("playlist-editor"))
                .frame(frame)
                .show(ctx, |ui| {
                    ui.set_width((ctx.screen_rect().width() - 64.0).min(372.0));
                    studio::heading(ui, if create { "Create playlist" } else { "Edit playlist" }, 24.0);
                    ui.add_space(14.0);
                    let focus = std::mem::take(&mut editor.request_focus);
                    let enter = studio::playlist_field(ui, &mut editor.name, "Playlist title", focus, true);
                    ui.add_space(16.0);
                    studio::rule(ui);
                    ui.add_space(8.0);
                    studio::heading(ui, "Cover", 16.0);
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(58.0), egui::Sense::hover());
                        self.playlist_artwork.paint(ui, rect, editor.cover.as_ref());
                        ui.vertical(|ui| {
                            let ready = editor.cover_job.is_none();
                            if studio::dialog_button(ui, "Choose image", ready, false).clicked() {
                                editor.choose_cover(ctx, None);
                            }
                            ui.label(RichText::new("PNG, JPEG or WebP · drop a file here").size(12.0).color(p.muted));
                        });
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.add_enabled_ui(editor.cover_job.is_none(), |ui| {
                            if studio::settings_chip(ui, "Default", editor.cover.is_none()) {
                                editor.cover = None;
                                editor.cover_error = None;
                            }
                            for choice in library::PlaylistIcon::ALL {
                                let (glyph, label) = choice.appearance();
                                let selected = matches!(editor.cover, Some(library::PlaylistCover::Icon(icon)) if icon == choice);
                                if studio::header_button(ui, glyph, label, true, selected) {
                                    editor.cover = Some(library::PlaylistCover::Icon(choice));
                                    editor.cover_error = None;
                                }
                            }
                        });
                    });
                    if editor.cover_job.is_some() {
                        ui.spinner();
                    } else if let Some(error) = &editor.cover_error {
                        ui.label(RichText::new(error).color(p.muted));
                    }
                    ui.add_space(12.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let ready = !editor.name.trim().is_empty() && editor.cover_job.is_none();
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
                        playlist.cover = editor.cover;
                    }
                } else if let Some(id) =
                    self.create_playlist(name, editor.initial_track, editor.cover)
                {
                    self.navigate(ctx, Page::LocalPlaylist(id));
                }
            } else if modal.should_close() {
                self.playlist_picker = self
                    .playlist_editor
                    .take()
                    .and_then(|editor| editor.initial_track);
                ctx.request_repaint();
                return;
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

        let Some(track) = &self.playlist_picker else {
            return;
        };
        let mut selected = None;
        let mut create = false;
        let mut add_liked = false;
        let modal = egui::Modal::new(egui::Id::new("playlist-picker"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 64.0).min(380.0));
                ui.horizontal(|ui| {
                    studio::dialog_badge(ui, "queue", 38.0);
                    studio::heading(ui, "Add to playlist", 22.0);
                });
                ui.add_space(10.0);
                let url = track.cover_url();
                studio::playlist_card(
                    ui,
                    &track.title,
                    &track.artist,
                    |ui, rect| {
                        if let Some(cover) = self.thumbnails.thumbnail(ui, rect, url.as_deref()) {
                            studio::rounded_artwork(ui, rect, cover, 7);
                        } else {
                            studio::icon(ui.painter(), rect.center(), "note", p.primary);
                        }
                    },
                    |_| {},
                );
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .max_height((ctx.screen_rect().height() * 0.36).clamp(56.0, 240.0))
                    .show(ui, |ui| {
                        let liked = self
                            .preferences
                            .liked
                            .iter()
                            .any(|entry| entry.id == track.id);
                        studio::playlist_card(
                            ui,
                            "Liked Songs",
                            "Your favorite songs",
                            |ui, rect| {
                                ui.painter().rect_filled(rect, 8, p.selected);
                                studio::icon(ui.painter(), rect.center(), "♥", p.on_selected);
                            },
                            |ui| {
                                add_liked = studio::dialog_button(
                                    ui,
                                    if liked { "Added" } else { "Add" },
                                    !liked,
                                    true,
                                )
                                .clicked();
                            },
                        );
                        ui.add_space(4.0);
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
                            studio::playlist_card(
                                ui,
                                &playlist.name,
                                &detail,
                                |ui, rect| {
                                    self.playlist_artwork
                                        .paint(ui, rect, playlist.cover.as_ref());
                                },
                                |ui| {
                                    if studio::dialog_button(
                                        ui,
                                        if added { "Added" } else { "Add" },
                                        !added,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        selected = Some(playlist.id.clone());
                                    }
                                },
                            );
                            ui.add_space(4.0);
                        }
                    });
                ui.add_space(10.0);
                studio::rule(ui);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    create = studio::dialog_button(ui, "New playlist", true, false).clicked();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if studio::dialog_button(ui, "Close", true, false).clicked() {
                            ui.close();
                        }
                    });
                });
            });
        if create || add_liked || selected.is_some() || modal.should_close() {
            let track = self.playlist_picker.take().unwrap();
            if create {
                self.playlist_editor = Some(PlaylistEditor {
                    initial_track: Some(track),
                    request_focus: true,
                    ..Default::default()
                });
                ctx.request_repaint();
            } else if add_liked {
                if !self
                    .preferences
                    .liked
                    .iter()
                    .any(|entry| entry.id == track.id)
                {
                    self.preferences.liked.push(track);
                }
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
            TrackAction::Enqueue(track) => self.queue.push_back(QueuedTrack {
                track,
                explicit: true,
            }),
            TrackAction::RemoveLiked(id) => self.preferences.liked.retain(|track| track.id != id),
            TrackAction::Undownload(id) => {
                if let Some(index) = self
                    .preferences
                    .downloads
                    .iter()
                    .position(|entry| entry.track.id == id)
                {
                    let entry = &self.preferences.downloads[index];
                    if let Err(error) = library::remove_download(entry) {
                        self.library_status = Some(error.clone());
                        self.playback_status = error;
                    } else {
                        self.preferences.downloads.remove(index);
                        self.library_status = None;
                    }
                }
            }
            TrackAction::AddToPlaylist(track) => {
                self.playlist_picker = Some(track);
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
            self.downloading_track = None;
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
            self.downloading_track = Some(track.id.clone());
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

    fn lyrics_page(&mut self, ui: &mut egui::Ui, chrome: f32) {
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
            (position, self.lyrics_offset, chrome),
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
            let search_playback = self.search_playback;
            if self.play(title, &source) {
                self.search_playback = search_playback;
                self.current_track = track;
            }
        }
    }

    fn stop_playback(&mut self) {
        if let Some(player) = &self.player {
            match player.command(&["stop"]) {
                Ok(()) => {
                    self.radio = Radio::default();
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
        if !typing
            && self.lyrics_activity.is_some()
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.lyrics_activity = None;
        }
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
                MediaControlEvent::Next if self.can_play_next() => self.play_next(),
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
        let duration = self
            .player
            .as_ref()
            .filter(|_| self.active)
            .and_then(|player| player.number(c"duration"))
            .and_then(|duration| Duration::try_from_secs_f64(duration).ok());
        let track_changed = self.current != self.published_media_title;
        if track_changed || duration != self.published_media_duration {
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
            self.published_media_duration = duration;
        }
        // Publish progress after mpv has loaded the track and throughout playback.
        if track_changed
            || state != self.published_media_state
            || (state.is_some()
                && self.published_media_progress_at.elapsed() >= Duration::from_millis(250))
        {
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
            self.published_media_progress_at = Instant::now();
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
                let mut seed = [0; 8];
                if getrandom::fill(&mut seed).is_ok() {
                    self.shuffle_seed = u64::from_le_bytes(seed);
                }
                self.radio = Radio::default();
                self.search_playback = false;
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

    fn play_track(&mut self, track: Track) -> bool {
        let previous = self
            .current_track
            .clone()
            .filter(|previous| previous.id != track.id);
        let started = self.start_track(track);
        if started && let Some(previous) = previous {
            self.played.push(previous);
            if self.played.len() > 100 {
                self.played.remove(0);
            }
        }
        started
    }

    fn continue_track(&mut self, track: Track) -> bool {
        let search_playback = self.search_playback;
        let started = self.play_track(track);
        self.search_playback = search_playback;
        started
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

    fn can_play_next(&self) -> bool {
        !self.queue.is_empty()
            || (self.current_track.is_some()
                && (self.preferences.repeat == Repeat::All
                    || (self.active
                        && self.preferences.autoplay
                        && self.preferences.repeat == Repeat::Off)))
    }

    fn update_radio(&mut self, ctx: &egui::Context) {
        if !self.preferences.autoplay || self.preferences.repeat != Repeat::Off {
            if self.radio.advance {
                self.playback_status = "Playback finished.".into();
            }
            self.radio = Radio::default();
            return;
        }
        if !self.queue.is_empty() {
            if self.radio.advance {
                self.radio.advance = false;
                self.play_next();
            }
            return;
        }
        if let Some(pending) = &self.radio.pending {
            match pending.try_recv() {
                Ok(result) => {
                    self.radio.pending = None;
                    self.radio.tracks = result
                        .map(|tracks| {
                            let mut ids: std::collections::HashSet<_> = self
                                .played
                                .iter()
                                .chain(&self.current_track)
                                .map(|track| track.id.as_str())
                                .collect();
                            tracks
                                .iter()
                                .filter(|track| ids.insert(track.id.as_str()))
                                .cloned()
                                .collect()
                        })
                        .unwrap_or_default();
                }
                Err(mpsc::TryRecvError::Disconnected) => self.radio.pending = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        if self.radio.advance
            && let Some(next) = self.radio.tracks.pop_front()
        {
            let remaining = std::mem::take(&mut self.radio.tracks);
            self.radio.advance = false;
            if self.continue_track(next) {
                self.radio.requested = !remaining.is_empty();
                self.radio.tracks = remaining;
            }
            return;
        }

        if !self.radio.requested
            && (self.radio.advance || (self.active && self.playback_started.is_some()))
            && let Some(track) = &self.current_track
        {
            let seed = track.id.clone();
            let agent = self.agent.clone();
            let ctx = ctx.clone();
            let (send, pending) = mpsc::channel();
            self.radio.requested = true;
            self.radio.pending = Some(pending);
            std::thread::spawn(move || {
                let _ = send.send(catalog::radio(&agent, &seed));
                ctx.request_repaint();
            });
        }
        if self.radio.advance && self.radio.pending.is_none() {
            self.radio.advance = false;
            if !self.active {
                self.playback_status = "No similar tracks available.".into();
            }
        }
    }

    fn next_queue_index(&self) -> usize {
        if self.preferences.shuffle && !self.search_playback && self.queue.len() > 1 {
            (self.shuffle_seed % self.queue.len() as u64) as usize
        } else {
            0
        }
    }

    fn next_track_label(&self) -> String {
        let track = self
            .queue
            .get(self.next_queue_index())
            .map(|entry| &entry.track)
            .or_else(|| match self.preferences.repeat {
                Repeat::All => self.current_track.as_ref(),
                Repeat::Off if self.preferences.autoplay => self.radio.tracks.front(),
                _ => None,
            });
        match track {
            Some(track) if track.artist.is_empty() => format!("Next: {}", track.title),
            Some(track) => format!("Next: {} · {}", track.title, track.artist),
            None if self.radio.pending.is_some() => "Finding similar songs…".to_owned(),
            None => "Next track".to_owned(),
        }
    }

    fn play_next(&mut self) {
        let index = self.next_queue_index();
        if let Some(track) = self.queue.remove(index) {
            if self.preferences.repeat == Repeat::All
                && let Some(current) = self.current_track.clone()
            {
                self.queue.push_back(QueuedTrack {
                    track: current,
                    explicit: false,
                });
            }
            self.continue_track(track.track);
        } else if self.preferences.repeat == Repeat::All
            && let Some(current) = self.current_track.clone()
        {
            self.continue_track(current);
        } else if self.preferences.autoplay
            && self.preferences.repeat == Repeat::Off
            && self.current_track.is_some()
        {
            self.radio.advance = true;
            if !self.active {
                self.playback_status = "Finding similar songs…".into();
            }
        }
    }

    fn previous_restarts_current(&self) -> bool {
        self.active
            && self
                .player
                .as_ref()
                .and_then(|player| player.number(c"time-pos"))
                .is_some_and(|position| position > 3.0)
    }

    fn previous_track_label(&self) -> String {
        if self.previous_restarts_current() {
            return "Previous · Restart current track".into();
        }
        match self.played.last() {
            Some(track) if track.artist.is_empty() => format!("Previous: {}", track.title),
            Some(track) => format!("Previous: {} · {}", track.title, track.artist),
            None => "Previous track".into(),
        }
    }

    fn play_previous(&mut self) {
        if self.previous_restarts_current() {
            self.seek(0.0);
        } else if let Some(previous) = self.played.pop() {
            let current = self.current_track.clone();
            let search_playback = self.search_playback;
            if self.start_track(previous.clone()) {
                self.search_playback = search_playback;
                if let Some(current) = current {
                    self.queue.push_front(QueuedTrack {
                        track: current,
                        explicit: false,
                    });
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
                        self.continue_track(track);
                    } else {
                        self.play_next();
                    }
                }
                PlaybackEvent::Failed(message) => {
                    self.playback_failed(message);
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

    fn playback_failed(&mut self, message: String) {
        self.active = false;
        self.playback_started = None;
        if let Some(track) = self.current_track.clone()
            && self
                .playback_source
                .as_deref()
                .is_some_and(|source| !source.starts_with("https://"))
        {
            let search_playback = self.search_playback;
            let source = format!("https://www.youtube.com/watch?v={}", track.id);
            if self.play(track.title.clone(), &source) {
                self.search_playback = search_playback;
                self.current_track = Some(track);
                self.playback_status = "Local audio unreadable. Trying stream…".into();
                return;
            }
        }
        self.playback_status = message;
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
                seek = studio::transport_slider(
                    ui,
                    "Playback position",
                    &mut position,
                    duration,
                    width,
                    true,
                );
                next = studio::icon_button(ui, "→", &self.next_track_label(), self.can_play_next())
                    .clicked();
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

    fn queue_panel(&mut self, ctx: &egui::Context, progress: f32) {
        let p = theme::palette(ctx);
        let width = (ctx.screen_rect().width() * 0.32).clamp(180.0, 320.0);
        egui::SidePanel::right("play-queue")
            .exact_width(width * progress)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.low))
            .show(ctx, |panel| {
                let height = panel.max_rect().height();
                let ui = &mut studio::motion_panel(
                    panel,
                    egui::vec2(width, height),
                    egui::Align2::LEFT_TOP,
                    egui::vec2(12.0, 12.0),
                    progress,
                );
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
                            let track = &self.queue[index].track;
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
                    self.play_track(track.track);
                }
            });
    }

    fn now_playing_panel(&mut self, ctx: &egui::Context, progress: f32) {
        let p = theme::palette(ctx);
        let width = if ctx.screen_rect().width() < 1100.0 {
            244.0
        } else {
            280.0
        };
        egui::SidePanel::right("now-playing")
            .exact_width(width * progress)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.low))
            .show(ctx, |panel| {
                let height = panel.max_rect().height();
                let ui = &mut studio::motion_panel(
                    panel,
                    egui::vec2(width, height),
                    egui::Align2::LEFT_TOP,
                    egui::vec2(16.0, 12.0),
                    progress,
                );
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
                        self.playlist_picker = Some(track.clone());
                    }
                }
                ui.add_space(16.0);
                studio::rule(ui);
                studio::heading(ui, "Up next", 16.0);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let mut selected = None;
                    for (index, entry) in self.queue.iter().enumerate() {
                        let track = &entry.track;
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
                        self.play_track(track.track);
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
                )
                .on_hover_text(detail);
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
            if self.search_playback {
                "Shuffle unavailable for Search playback"
            } else if self.preferences.shuffle {
                "Disable shuffle"
            } else {
                "Enable shuffle"
            },
            36.0,
            !self.search_playback,
            self.preferences.shuffle && !self.search_playback,
            false,
        ) {
            self.preferences.shuffle = !self.preferences.shuffle;
        }
        let previous = studio::transport_icon(
            &mut controls,
            "previous",
            &self.previous_track_label(),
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
            &self.next_track_label(),
            36.0,
            self.can_play_next(),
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
        let now_playing_available =
            ui.ctx().screen_rect().width() >= 900.0 && self.current.is_some();
        let now_playing_open =
            now_playing_available && self.preferences.show_now_playing && !self.queue_open;
        if studio::transport_icon(
            &mut tools,
            "info",
            if now_playing_open {
                "Hide Now Playing"
            } else {
                "Show Now Playing"
            },
            32.0,
            now_playing_available,
            now_playing_open,
            true,
        ) {
            self.preferences.show_now_playing =
                self.queue_open || !self.preferences.show_now_playing;
            self.queue_open = false;
        }
        if studio::transport_icon(
            &mut tools,
            "queue",
            if self.queue_open {
                "Hide Queue"
            } else {
                "Show Queue"
            },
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
                "Show lyrics"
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
            let downloading = current
                .as_ref()
                .is_some_and(|track| self.downloading_track.as_deref() == Some(track.id.as_str()));
            let (glyph, label) = if downloaded {
                ("download-complete", "Downloaded")
            } else if downloading {
                ("download-pending", "Downloading…")
            } else {
                ("↓", "Download")
            };
            if studio::transport_icon(
                &mut tools,
                glyph,
                label,
                32.0,
                !downloaded && current.is_some() && self.download_job.is_none(),
                downloaded || downloading,
                false,
            ) && let Some(track) = current
            {
                self.track_action(TrackAction::Download(track));
            }
        }
        let spacing = tools.spacing().item_spacing.x;
        let volume_label_width = 34.0;
        let volume_reserve = volume_label_width + 24.0 + 2.0 * spacing;
        let show_stop = right.width() >= 310.0
            && tools.available_width() >= volume_reserve + 42.0 + 24.0 + spacing;
        let available_slider_width =
            tools.available_width() - volume_reserve - if show_stop { 24.0 + spacing } else { 0.0 };
        let volume_change = if available_slider_width >= 42.0 {
            let (label, _) = tools
                .allocate_exact_size(egui::vec2(volume_label_width, 24.0), egui::Sense::hover());
            let changed = studio::transport_slider(
                &mut tools,
                "Volume",
                &mut self.preferences.volume,
                100.0,
                available_slider_width.min(86.0),
                false,
            );
            tools.painter().text(
                label.center(),
                egui::Align2::CENTER_CENTER,
                format!("{:.0}%", self.preferences.volume),
                egui::FontId::proportional(12.0),
                p.muted,
            );
            changed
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
        let stop = if show_stop {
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
        self.update_radio(ctx);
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
            if let Some(editor) = &mut self.playlist_editor {
                editor.choose_cover(ctx, Some(path));
            } else {
                self.open_local(path);
            }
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
                input.pointer.delta() != egui::Vec2::ZERO
                    || input.pointer.any_down()
                    || input.raw_scroll_delta != egui::Vec2::ZERO
                    || input
                        .events
                        .iter()
                        .any(|event| matches!(event, egui::Event::Key { pressed: true, .. }))
            }) || self.playlist_picker.is_some()
                || self.playlist_editor.is_some()
                || self.playlist_delete.is_some()
            {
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
        let chrome = studio::motion(ctx, egui::Id::new("lyrics-chrome"), !immersive, 0.42);
        if chrome > 0.0 {
            self.top_bar(ctx, chrome);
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
        if chrome > 0.0 && (self.current.is_some() || !self.playback_status.is_empty()) {
            egui::TopBottomPanel::bottom("playback")
                .exact_height(102.0 * chrome)
                .frame(egui::Frame::new().fill(p.container))
                .show(ctx, |panel| {
                    let width = panel.max_rect().width();
                    let ui = &mut studio::motion_panel(
                        panel,
                        egui::vec2(width, 102.0),
                        egui::Align2::LEFT_TOP,
                        egui::vec2(14.0, 0.0),
                        chrome,
                    );
                    studio::rule(ui);
                    self.player_bar(ui);
                });
        }

        if chrome > 0.0 {
            self.sidebar(ctx, chrome);
        }
        let queue = studio::motion(
            ctx,
            egui::Id::new("queue-panel-motion"),
            self.queue_open,
            0.24,
        ) * chrome;
        let now_playing = studio::motion(
            ctx,
            egui::Id::new("now-playing-motion"),
            !self.queue_open
                && self.preferences.show_now_playing
                && ctx.screen_rect().width() >= 900.0
                && self.current.is_some(),
            0.24,
        ) * chrome;
        if queue > 0.0 {
            self.queue_panel(ctx, queue);
        }
        if now_playing > 0.0 {
            self.now_playing_panel(ctx, now_playing);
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

        let lyrics_open = self.lyrics_activity.is_some();
        let lyrics_fade = studio::motion(ctx, egui::Id::new("lyrics-page"), lyrics_open, 0.26);
        if lyrics_open {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| {
                    ui.set_opacity(lyrics_fade);
                    self.lyrics_page(ui, chrome);
                });
            self.playlist_dialog(ctx);
            return;
        }
        egui::CentralPanel::default()
            .frame(studio::panel(p.background, 24, 24))
            .show(ctx, |ui| {
                if lyrics_fade > 0.0 {
                    ui.set_opacity((1.0 - lyrics_fade).max(0.28));
                }
                let title = match &self.page {
                    Page::Home => "Listen now".into(),
                    Page::Liked => "Liked songs".into(),
                    Page::Local => "Local music".into(),
                    Page::Downloads => "Downloads".into(),
                    Page::Cached => "Cached".into(),
                    Page::LocalPlaylist(_) => "Playlist".into(),
                    Page::Settings => "Settings".into(),
                    Page::Search(query) if query.is_empty() => "Search".into(),
                    Page::Search(_) => String::new(),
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
                } else if !title.is_empty() {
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
                            studio::eyebrow(ui, "PLAYBACK");
                            studio::settings_card(ui, 0, 1, |ui| {
                                studio::settings_row(
                                    ui,
                                    "♫",
                                    "Autoplay",
                                    "Play similar songs when the queue ends",
                                    |ui| {
                                        studio::switch(
                                            ui,
                                            "Autoplay",
                                            &mut self.preferences.autoplay,
                                        );
                                    },
                                );
                            });
                            ui.add_space(16.0);
                            studio::eyebrow(ui, "DESKTOP PLAYBACK WIDGETS");
                            studio::settings_card(ui, 0, 1, |ui| {
                                studio::settings_row(
                                    ui,
                                    "mini-player",
                                    "Floating music player",
                                    "",
                                    |ui| {
                                        studio::switch(
                                            ui,
                                            "Floating music player",
                                            &mut self.preferences.floating_player,
                                        )
                                    },
                                );
                            });
                            let lyrics_settings = &mut self.preferences.wallpaper_lyrics;
                            studio::settings_card(ui, 0, 1, |ui| {
                                studio::settings_row(
                                    ui,
                                    "lyrics",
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
                                    "spectrum",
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
                            });
                            studio::settings_card(ui, 1, 8, |ui| {
                                studio::settings_row(
                                    ui,
                                    "spectrum",
                                    "Draw visualizer as a wave",
                                    "",
                                    |ui| {
                                        studio::switch(
                                            ui,
                                            "Draw visualizer as a wave",
                                            &mut settings.wave,
                                        );
                                    },
                                );
                            });
                            studio::settings_card(ui, 2, 8, |ui| {
                                studio::settings_row(
                                    ui,
                                    "mini-player",
                                    "Hide in Metrolist fullscreen",
                                    "",
                                    |ui| {
                                        studio::switch(
                                            ui,
                                            "Hide in Metrolist fullscreen",
                                            &mut settings.hide_fullscreen,
                                        );
                                    },
                                );
                            });
                            let mut opacity = u16::from(settings.opacity);
                            for (index, (label, value, min, max, unit)) in [
                                (
                                    "Visualizer height",
                                    &mut settings.height,
                                    40.0,
                                    480.0,
                                    " px",
                                ),
                                ("Bar width", &mut settings.width, 3.0, 50.0, " px"),
                                ("Bar spacing", &mut settings.spacing, 0.0, 12.0, " px"),
                                ("Bar rounding", &mut settings.rounding, 0.0, 12.0, " px"),
                                ("Visualizer opacity", &mut opacity, 0.0, 100.0, "%"),
                            ]
                            .into_iter()
                            .enumerate()
                            {
                                studio::settings_card(ui, index + 3, 8, |ui| {
                                    let mut amount = f64::from(*value);
                                    if studio::settings_slider(
                                        ui,
                                        label,
                                        &mut amount,
                                        min,
                                        max,
                                        unit,
                                    ) {
                                        *value = amount as u16;
                                    }
                                });
                            }
                            settings.opacity = opacity as u8;
                            ui.add_space(16.0);
                            self.appearance(ui);
                            ui.add_space(14.0);
                            studio::eyebrow(ui, "AUDIO CACHE");
                            let previous_limit = self.preferences.cache_limit_mib;
                            studio::settings_card(ui, 0, 1, |ui| {
                                let summary = if previous_limit == 0 {
                                    "Caching disabled".to_owned()
                                } else {
                                    format!(
                                        "{} songs cached by Metrolist Rust",
                                        self.native_cache.len()
                                    )
                                };
                                studio::settings_row(
                                    ui,
                                    "storage",
                                    "Cache size limit",
                                    &summary,
                                    |_| {},
                                );
                                ui.add_space(8.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                                    for limit in cache::LIMITS_MIB {
                                        let label = if limit == 0 {
                                            "Disabled".into()
                                        } else {
                                            format!("{limit} MB")
                                        };
                                        if studio::settings_chip(
                                            ui,
                                            &label,
                                            previous_limit == limit,
                                        ) {
                                            self.preferences.cache_limit_mib = limit;
                                        }
                                    }
                                });
                            });
                            if previous_limit != self.preferences.cache_limit_mib {
                                self.refresh_native_cache();
                            }

                            ui.add_space(14.0);
                            if ui
                                .scope(|ui| {
                                    studio::settings_slider(
                                        ui,
                                        "Volume",
                                        &mut self.preferences.volume,
                                        0.0,
                                        100.0,
                                        "%",
                                    )
                                })
                                .inner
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

                let columns = TrackColumns::new(ui.available_width());
                columns.header(ui, 58.0, 4.0);
                enum Action {
                    TrackControl(TrackAction),
                    Play(usize),
                }

                let mut action = None;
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
                                let label_width = columns.title_width(ui);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(label_width, 40.0),
                                    egui::Layout::top_down(egui::Align::LEFT),
                                    |ui| {
                                        ui.set_width(label_width);
                                        ui.add(
                                            egui::Label::new(RichText::new(&track.title).strong())
                                                .truncate(),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&track.artist)
                                                    .size(12.0)
                                                    .color(p.muted),
                                            )
                                            .truncate(),
                                        );
                                    },
                                );
                                columns.album(ui, track);
                                columns.duration(ui, track);
                                if let Some(choice) = track_controls(
                                    ui,
                                    track,
                                    &self.preferences,
                                    &self.page,
                                    self.download_job.is_some(),
                                ) {
                                    action = Some(Action::TrackControl(choice));
                                }
                            }
                        }
                    });
                match action {
                    Some(Action::TrackControl(action)) => self.track_action(action),
                    Some(Action::Play(index)) => {
                        if matches!(self.page, Page::Playlist { .. }) {
                            let playlist = tracks.to_vec();
                            self.play_collection_at(&playlist, index);
                        } else if let Some(track) = tracks.get(index) {
                            self.play_track(track.clone());
                        }
                    }
                    None => {}
                }
            });
        self.playlist_dialog(ctx);
    }
}

struct TrackColumns {
    album_width: f32,
}

impl TrackColumns {
    const DURATION_WIDTH: f32 = 50.0;

    fn new(width: f32) -> Self {
        Self {
            album_width: if width >= 580.0 {
                (width * 0.53 - 162.0).max(125.0)
            } else {
                0.0
            },
        }
    }

    fn controls_width(ui: &egui::Ui) -> f32 {
        84.0 + ui.spacing().item_spacing.x * 2.0
    }

    fn title_width(&self, ui: &egui::Ui) -> f32 {
        let gaps = if self.album_width > 0.0 { 3.0 } else { 2.0 };
        (ui.available_width()
            - Self::controls_width(ui)
            - Self::DURATION_WIDTH
            - self.album_width
            - gaps * ui.spacing().item_spacing.x)
            .max(20.0)
    }

    fn header(&self, ui: &mut egui::Ui, start: f32, end: f32) {
        let p = theme::palette(ui.ctx());
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
        let gap = ui.spacing().item_spacing.x;
        let length_right = rect.right() - end - Self::controls_width(ui) - gap;
        for (label, x, align) in [
            ("Title", rect.left() + start, egui::Align2::LEFT_CENTER),
            (
                "Album",
                length_right - Self::DURATION_WIDTH - gap - self.album_width,
                egui::Align2::LEFT_CENTER,
            ),
            ("Time", length_right, egui::Align2::RIGHT_CENTER),
        ] {
            if label != "Album" || self.album_width > 0.0 {
                ui.painter().text(
                    egui::pos2(x, rect.center().y),
                    align,
                    label,
                    egui::FontId::proportional(12.0),
                    p.muted,
                );
            }
        }
        studio::rule(ui);
    }

    fn album(&self, ui: &mut egui::Ui, track: &Track) {
        if self.album_width > 0.0 {
            Self::cell(
                ui,
                self.album_width,
                track
                    .album
                    .as_deref()
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or("—"),
                egui::Align2::LEFT_CENTER,
            );
        }
    }

    fn duration(&self, ui: &mut egui::Ui, track: &Track) {
        let value = track
            .duration_ms
            .map_or_else(|| "—".to_owned(), |ms| format_time(ms as f64 / 1000.0));
        Self::cell(ui, Self::DURATION_WIDTH, &value, egui::Align2::RIGHT_CENTER);
    }

    fn cell(ui: &mut egui::Ui, width: f32, value: &str, align: egui::Align2) {
        let p = theme::palette(ui.ctx());
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, 24.0), egui::Sense::hover());
        let mut job = egui::text::LayoutJob::single_section(
            value.to_owned(),
            egui::TextFormat::simple(egui::FontId::proportional(13.0), p.muted),
        );
        job.wrap.max_width = rect.width();
        job.wrap.max_rows = 1;
        let galley = ui.fonts(|fonts| fonts.layout_job(job));
        if galley.elided {
            response.on_hover_text(value);
        }
        let text_rect = align.align_size_within_rect(galley.size(), rect);
        ui.painter()
            .with_clip_rect(rect)
            .galley(text_rect.min, galley, p.muted);
    }
}

fn track_controls(
    ui: &mut egui::Ui,
    track: &Track,
    preferences: &Preferences,
    page: &Page,
    downloading: bool,
) -> Option<TrackAction> {
    let downloaded = preferences
        .downloads
        .iter()
        .any(|entry| entry.track.id == track.id);
    let playlist = studio::track_button(ui, "playlist-add", "Add to playlist", true);
    let (icon, label) = if downloaded {
        ("download-complete", "Downloaded")
    } else {
        ("↓", "Download")
    };
    let download = studio::track_button(ui, icon, label, !downloaded && !downloading);
    let mut action = if playlist.clicked() {
        Some(TrackAction::AddToPlaylist(track.clone()))
    } else if download.clicked() {
        Some(TrackAction::Download(track.clone()))
    } else {
        None
    };

    egui::Popup::menu(&studio::track_button(ui, "•••", "More actions", true)).show(|ui| {
        ui.set_min_width(178.0);
        ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
        if ui.button("Add to queue").clicked() {
            action = Some(TrackAction::Enqueue(track.clone()));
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
        if matches!(page, Page::Liked) && ui.button("Remove from Liked Songs").clicked() {
            action = Some(TrackAction::RemoveLiked(track.id.clone()));
            ui.close();
        }
        if downloaded && ui.button("Remove download").clicked() {
            action = Some(TrackAction::Undownload(track.id.clone()));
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
