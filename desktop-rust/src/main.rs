#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod account;
mod app_font;
mod backup;
mod cache;
mod catalog;
mod collection;
mod desktop_options;
mod expanded;
#[cfg(target_os = "linux")]
mod hyprland;
mod library;
mod lyrics;
mod matugen;
mod offline_pages;
mod player;
mod search_rank;
mod search_ui;
mod studio;
mod theme;
mod together;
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
    Home(
        Vec<Track>,
        Vec<Section>,
        Vec<catalog::HomeChip>,
        Option<catalog::Continuation>,
    ),
    Tracks(Vec<Track>),
    Sections(Vec<Section>),
}

#[derive(Clone, PartialEq, Eq)]
enum Page {
    Together,
    Home,
    Library,
    History,
    Statistics,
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
    content_filters: catalog::ContentFilters,
    desktop: desktop_options::Options,
    together: together::Options,
    schedule: backup::Schedule,
    liked: Vec<Track>,
    recent_searches: Vec<Track>,
    listens: VecDeque<desktop_options::Listen>,
    local_playlists: Vec<library::Playlist>,
    downloads: Vec<library::Download>,
    imported_kotlin: bool,
    local_files: Vec<PathBuf>,
    floating_player: bool,
    pin_miniplayer: bool,
    visualizer: visualizer::Settings,
    wallpaper_lyrics: wallpaper_lyrics::Settings,
    volume: f64,
    muted: bool,
    cache_limit_mib: u16,
    collapsed_library: bool,
    ui_parity_revision: u8,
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
            content_filters: Default::default(),
            desktop: Default::default(),
            together: Default::default(),
            schedule: Default::default(),
            liked: Vec::new(),
            recent_searches: Vec::new(),
            listens: VecDeque::new(),
            local_playlists: Vec::new(),
            downloads: Vec::new(),
            imported_kotlin: false,
            local_files: Vec::new(),
            floating_player: false,
            pin_miniplayer: false,
            visualizer: visualizer::Settings::default(),
            wallpaper_lyrics: wallpaper_lyrics::Settings::default(),
            volume: 75.0,
            muted: false,
            cache_limit_mib: cache::DEFAULT_LIMIT_MIB,
            collapsed_library: true,
            ui_parity_revision: 0,
            shuffle: false,
            autoplay: true,
            repeat: Repeat::Off,
            show_now_playing: false,
            pure_black: false,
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
    Suggest(Track),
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

struct HomeSnapshot {
    tracks: Vec<Track>,
    sections: Vec<Section>,
    chips: Vec<catalog::HomeChip>,
    paging: catalog::Paging,
}
struct Desktop {
    agent: ureq::Agent,
    query: String,
    page: Page,
    history: Vec<Page>,
    forward: Vec<Page>,
    shortcuts_open: bool,
    sleep_deadline: Option<Instant>,
    settings_query: String,
    settings_category: usize,
    collection: collection::Browser,
    #[cfg(target_os = "linux")]
    pin: hyprland::Pin,
    page_started: Instant,
    expanded: bool,
    room: together::Session,
    backup: backup::Backup,
    queue_open: bool,
    search_due: Option<Instant>,
    artwork: studio::Artwork,
    playlist_artwork: PlaylistArtwork,
    album_art: studio::Artwork,
    theme: theme::AnimatedPalette,
    matugen: matugen::Watcher,
    font_picker: app_font::Picker,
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
    home_chips: Vec<catalog::HomeChip>,
    home_chip: Option<catalog::HomeChip>,
    search_category: Option<Category>,
    filtered_results: Option<Result<Vec<Section>, String>>,
    filter_request: Option<Receiver<Result<catalog::CatalogPage, String>>>,
    supplemental_songs: Option<Receiver<Result<catalog::CatalogPage, String>>>,
    home_snapshot: Option<HomeSnapshot>,
    filter_cache: std::collections::HashMap<Category, (Vec<Section>, catalog::Paging)>,
    paging: catalog::Paging,
    page_request: Option<Receiver<Result<catalog::CatalogPage, String>>>,
    page_error: Option<String>,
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
        if preferences.ui_parity_revision == 0 {
            preferences.collapsed_library = true;
            preferences.desktop.hero = false;
            preferences.ui_parity_revision = 1;
        }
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
        #[cfg(debug_assertions)]
        if std::env::var_os("METROLIST_UI_QA").is_some() {
            preferences.pure_black = false;
            preferences.dynamic_color = false;
            preferences.fallback_color = 0x517FDE;
            preferences.collapsed_library = true;
            preferences.desktop.hero = false;
        }
        studio::configure(ctx);
        ctx.set_zoom_factor((preferences.desktop.scale as f32 / 100.).clamp(0.8, 1.5));
        let mut app = Self {
            agent: catalog::client(),
            query: String::new(),
            page: Page::Home,
            history: Vec::new(),
            forward: Vec::new(),
            shortcuts_open: false,
            sleep_deadline: None,
            settings_query: String::new(),
            settings_category: 0,
            collection: Default::default(),
            #[cfg(target_os = "linux")]
            pin: Default::default(),
            page_started: Instant::now(),
            expanded: false,
            room: Default::default(),
            backup: Default::default(),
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
            matugen: Default::default(),
            font_picker: app_font::Picker::restore(ctx, preferences.desktop.font.clone()),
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
            home_chips: Vec::new(),
            home_chip: None,
            search_category: None,
            filtered_results: None,
            filter_request: None,
            supplemental_songs: None,
            home_snapshot: None,
            filter_cache: Default::default(),
            paging: Default::default(),
            page_request: None,
            page_error: None,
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
        #[cfg(debug_assertions)]
        if std::env::var_os("METROLIST_UI_QA").is_some() {
            app.qa_fixture(ctx);
            return app;
        }
        app.load(ctx, Page::Home);
        app
    }

    #[cfg(debug_assertions)]
    fn qa_fixture(&mut self, ctx: &egui::Context) {
        let tracks = (0..27)
            .map(|index| {
                let id = format!("QADEMO{index:05}");
                let url = format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg");
                let texture = self.thumbnails.qa_insert(ctx, &url, index);
                if index == 0 {
                    self.album_art.qa_set(&url, texture);
                }
                Track {
                    content: Default::default(),
                    id,
                    title: format!("QA track {:02}", index + 1),
                    artist: format!("Synthetic artist {}", index % 7 + 1),
                    album: Some("Illustrative album".into()),
                    artwork: Some(url),
                    duration_ms: Some(220_000),
                }
            })
            .collect::<Vec<_>>();
        self.results = Ok(tracks.clone());
        self.sections = vec![
            Section {
                title: "Covers and remixes · QA".into(),
                items: tracks[..24].iter().cloned().map(Item::Song).collect(),
            },
            Section {
                title: "New releases · QA".into(),
                items: tracks[18..].iter().cloned().map(Item::Song).collect(),
            },
        ];
        self.preferences.liked = tracks[..3].to_vec();
        self.preferences.local_playlists = vec![library::Playlist {
            id: "qa-collection".into(),
            name: "QA Playlist".into(),
            tracks: tracks[..5].to_vec(),
            cover: None,
        }];
        self.current = Some(tracks[0].title.clone());
        self.current_track = Some(tracks[0].clone());
        self.queue = tracks[1..9]
            .iter()
            .cloned()
            .map(|track| QueuedTrack {
                track,
                explicit: true,
            })
            .collect();
        self.lyrics = Some(Ok(lyrics::qa_lyrics()));
        self.home_chips = [
            "Energize",
            "Relax",
            "Feel good",
            "Party",
            "Commute",
            "Workout",
            "Romance",
            "Sad",
            "Focus",
            "Sleep",
        ]
        .into_iter()
        .map(|label| catalog::HomeChip {
            label: label.into(),
            browse_id: "FEmusic_home".into(),
            params: "qa".into(),
        })
        .collect();
        self.pending = None;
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
        self.expanded = false;
        self.lyrics_activity = None;
        self.search_due = None;
        if page != self.page {
            if !matches!((&self.page, &page), (Page::Search(_), Page::Search(_))) {
                self.page_started = Instant::now();
            }
            self.search_category = None;
        }
        self.sections.clear();
        self.filtered_results = None;
        self.filter_request = None;
        self.supplemental_songs = None;
        self.filter_cache.clear();
        self.paging = Default::default();
        self.page_request = None;
        self.page_error = None;
        if matches!(page, Page::Cached) {
            self.imported_cache = library::kotlin_cache();
            self.refresh_native_cache();
        }
        self.page = page.clone();
        #[cfg(debug_assertions)]
        if std::env::var_os("METROLIST_UI_QA").is_some()
            && matches!(page, Page::Home | Page::Search(_))
        {
            self.qa_fixture(ctx);
            return;
        }
        if matches!(
            page,
            Page::Liked
                | Page::Together
                | Page::Library
                | Page::History
                | Page::Statistics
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
        let home_chip = self.home_chip.clone();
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
                | Page::Together
                | Page::Library
                | Page::History
                | Page::Statistics
                | Page::Local
                | Page::Downloads
                | Page::Cached
                | Page::LocalPlaylist(_)
                | Page::Settings => return,
                Page::Home => catalog::home(&agent, home_chip.as_ref()).map(
                    |(tracks, sections, chips, continuation)| {
                        CatalogContent::Home(tracks, sections, chips, continuation)
                    },
                ),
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
            content: Default::default(),
            id: self.playback_source.clone()?,
            title: metadata.title.clone().or_else(|| self.current.clone())?,
            artist: metadata.artist.clone()?,
            album: metadata.album.clone(),
            artwork: None,
            duration_ms: None,
        })
    }

    fn load_lyrics(&mut self, ctx: &egui::Context) {
        #[cfg(debug_assertions)]
        if std::env::var_os("METROLIST_UI_QA").is_some() {
            return;
        }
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
        let dark = self.preferences.desktop.dark(ctx);
        let colors = self
            .matugen
            .poll(ctx, self.preferences.desktop.matugen, dark);
        if self
            .theme
            .external_palette(ctx, colors, dark, self.preferences.pure_black)
        {
            return;
        }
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
        self.theme.update(
            ctx,
            seed,
            self.preferences.pure_black,
            variant,
            self.preferences.desktop.dark(ctx),
            self.preferences.desktop.animations,
        );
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
        ui.add_enabled_ui(!self.preferences.desktop.matugen, |ui| {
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
            if self.preferences.desktop.matugen {
                ui.disable();
            }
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
        if self.stage_enabled(ctx) {
            self.legacy_top_bar(ctx, chrome);
            return;
        }
        let p = theme::palette(ctx);
        let search_id = egui::Id::new("global-search");
        egui::TopBottomPanel::top("navigation")
            .exact_height(48.0 * chrome)
            .frame(egui::Frame::new().fill(p.container))
            .show(ctx, |panel| {
                let width = panel.max_rect().width();
                let ui = &mut studio::motion_panel(
                    panel,
                    egui::vec2(width, 48.0),
                    egui::Align2::LEFT_BOTTOM,
                    egui::Vec2::ZERO,
                    chrome,
                );
                let outer = ui.max_rect();
                let bounds = |x: f32, y: f32, w: f32, h: f32| {
                    egui::Rect::from_min_size(outer.min + egui::vec2(x, y), egui::vec2(w, h))
                };
                let account = bounds(8.0, 5.0, 38.0, 38.0);
                let account_response =
                    ui.interact(account, ui.id().with("account"), egui::Sense::click());
                let pending = self.login.is_some();
                let label = if pending {
                    "Waiting for sign-in"
                } else if self.account.is_some() {
                    "Account settings"
                } else {
                    "Sign in"
                };
                account_response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, !pending, label)
                });
                let hover = studio::motion(
                    ctx,
                    account_response.id,
                    account_response.hovered() || account_response.has_focus(),
                    0.16,
                );
                ui.painter().circle_filled(
                    account.center(),
                    17.0,
                    p.high.lerp_to_gamma(p.highest, hover),
                );
                studio::material_icon(
                    ui.painter(),
                    account.center(),
                    "AccountCircle",
                    28.0,
                    p.text,
                );
                if account_response.on_hover_text(label).clicked() && !pending {
                    if self.account.is_some() {
                        self.navigate(ctx, Page::Settings);
                    } else {
                        self.sign_in(ctx);
                    }
                }
                let mut actions = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(bounds(52.0, 4.0, 116.0, 40.0))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                actions.spacing_mut().item_spacing.x = 0.0;
                if studio::history_arrow(&mut actions, true, !self.history.is_empty()) {
                    self.history_move(ctx, false);
                }
                if studio::history_arrow(&mut actions, false, !self.forward.is_empty()) {
                    self.history_move(ctx, true);
                }
                if studio::header_button(&mut actions, "↻", "Refresh", true, false) {
                    self.load(ctx, self.page.clone());
                }
                let field_width = if width >= 1100.0 {
                    420.0_f32
                } else {
                    280.0_f32
                }
                .min((width - 350.0).max(130.0));
                let field =
                    egui::Rect::from_center_size(outer.center(), egui::vec2(field_width, 36.0));
                let focus = ctx.memory(|mem| mem.has_focus(search_id));
                ui.painter().rect(
                    field,
                    18,
                    p.high
                        .lerp_to_gamma(p.highest, if focus { 0.35 } else { 0.0 }),
                    egui::Stroke::new(if focus { 1.5_f32 } else { 0.0_f32 }, p.primary),
                    egui::StrokeKind::Inside,
                );
                studio::material_icon(
                    ui.painter(),
                    field.left_center() + egui::vec2(20.0, 0.0),
                    "Search",
                    20.0,
                    p.muted,
                );
                let trailing = egui::Rect::from_center_size(
                    field.right_center() - egui::vec2(25.0, 0.0),
                    egui::vec2(42.0, 28.0),
                );
                let edit = egui::Rect::from_min_max(
                    field.min + egui::vec2(38.0, 3.0),
                    egui::pos2(trailing.left() - 4.0, field.bottom() - 3.0),
                );
                let response = ui.place(
                    edit,
                    egui::TextEdit::singleline(&mut self.query)
                        .id(search_id)
                        .frame(false)
                        .margin(egui::Margin::ZERO)
                        .vertical_align(egui::Align::Center)
                        .desired_width(edit.width())
                        .font(egui::FontId::proportional(14.0))
                        .char_limit(200)
                        .hint_text(RichText::new("Search music…").color(p.muted)),
                );
                if response.gained_focus() {
                    self.lyrics_activity = None;
                }
                if response.changed() {
                    self.search_due = Some(Instant::now() + Duration::from_millis(320));
                }
                if self.query.is_empty() {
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
                    let clear = ui
                        .interact(trailing, search_id.with("clear"), egui::Sense::click())
                        .on_hover_text("Clear search");
                    if clear.hovered() || clear.has_focus() {
                        ui.painter()
                            .circle_filled(trailing.center(), 14.0, p.highest);
                    }
                    studio::material_icon(ui.painter(), trailing.center(), "Close", 19.0, p.text);
                    if clear.clicked() {
                        self.query.clear();
                        self.navigate(ctx, Page::Search(String::new()));
                        ctx.memory_mut(|mem| mem.request_focus(search_id));
                    }
                }
                if response.lost_focus() && ctx.input(|input| input.key_pressed(egui::Key::Enter)) {
                    self.search_due = Some(Instant::now());
                }
                ctx.data_mut(|data| data.insert_temp(egui::Id::new("global-search-bounds"), field));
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
            });
    }

    fn legacy_top_bar(&mut self, ctx: &egui::Context, chrome: f32) {
        // Compose's empty placeholder occupies two lines at narrow window sizes.
        let stage = self.stage_enabled(ctx);
        let wrapped_hint = !stage && self.query.is_empty() && ctx.screen_rect().width() < 660.0;
        let field_height = if wrapped_hint { 71.0 } else { 56.0 };
        let header_height = field_height + 21.0;
        let p = theme::palette(ctx);
        egui::TopBottomPanel::top("navigation")
            .exact_height(header_height * chrome)
            .frame(egui::Frame::new().fill(p.low))
            .show(ctx, |panel| {
                let width = panel.max_rect().width();
                let ui = &mut studio::motion_panel(
                    panel,
                    egui::vec2(width, header_height),
                    egui::Align2::LEFT_BOTTOM,
                    egui::Vec2::ZERO,
                    chrome,
                );
                let outer = ui.max_rect();
                let divider_y = outer.bottom() - 0.5;
                ui.painter().hline(
                    outer.x_range(),
                    divider_y,
                    egui::Stroke::new(1.0_f32, p.outline_variant.gamma_multiply(0.25)),
                );
                let row = egui::Rect::from_min_max(
                    outer.min + egui::vec2(12.0, 10.0),
                    egui::pos2(outer.right() - 12.0, outer.bottom() - 11.0),
                );
                let mut row_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(row)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                row_ui.spacing_mut().item_spacing.x = 0.0;
                let ui = &mut row_ui;
                {
                    let search_id = egui::Id::new("global-search");
                    let home = matches!(self.page, Page::Home);
                    if studio::brand(ui) {
                        self.header_home(ctx, search_id, home);
                    }
                    ui.add_space(14.0);
                    if studio::history_arrow(ui, true, !self.history.is_empty()) {
                        self.history_move(ctx, false);
                    }
                    if studio::history_arrow(ui, false, !self.forward.is_empty()) {
                        self.history_move(ctx, true);
                    }
                    ui.add_space(8.0);

                    let show_home =
                        !self.preferences.collapsed_library && ctx.screen_rect().width() >= 700.0;
                    let account_width = if self.account.is_some() {
                        38.0
                    } else if self.login.is_some() {
                        164.0
                    } else {
                        96.0
                    };
                    // The Home button and Stage are Rust-only; leave room without
                    // moving the leading edge of the common search field.
                    let home_space = if show_home { 48.0 } else { 0.0 };
                    let stage_space = if stage { 515.0 } else { 0.0 };
                    let width =
                        (ui.available_width() - account_width - 16.0 - home_space - stage_space)
                            .clamp(if stage { 112.0 } else { 140.0 }, 520.0);
                    let focused = ctx.memory(|memory| memory.has_focus(search_id));
                    let (field, _) = ui
                        .allocate_exact_size(egui::vec2(width, field_height), egui::Sense::hover());
                    let surface = if focused { p.high } else { p.low };
                    ui.painter().rect(
                        field,
                        12,
                        surface,
                        egui::Stroke::new(
                            if focused { 2.0_f32 } else { 1.0_f32 },
                            if focused {
                                p.primary
                            } else {
                                p.outline_variant.gamma_multiply(0.6)
                            },
                        ),
                        egui::StrokeKind::Inside,
                    );

                    let search_icon = egui::Rect::from_center_size(
                        field.left_center() + egui::vec2(23.0, 0.0),
                        egui::Vec2::splat(40.0),
                    );
                    let icon_response =
                        ui.interact(search_icon, search_id.with("icon"), egui::Sense::click());
                    icon_response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Focus search")
                    });
                    studio::material_icon(
                        ui.painter(),
                        search_icon.center(),
                        "Search",
                        20.0,
                        p.muted,
                    );
                    if icon_response.clicked() {
                        ctx.memory_mut(|memory| memory.request_focus(search_id));
                    }

                    let show_shortcut = self.query.is_empty() && !focused && width >= 300.0;
                    let show_clear = !self.query.is_empty();
                    let trailing = egui::Rect::from_center_size(
                        field.right_center() - egui::vec2(31.0, 0.0),
                        egui::vec2(42.0, if show_clear { 40.0 } else { 21.0 }),
                    );
                    let edit = egui::Rect::from_min_max(
                        field.min + egui::vec2(48.0, 4.0),
                        egui::pos2(
                            if show_shortcut || show_clear {
                                trailing.left() - 4.0
                            } else {
                                field.right() - 12.0
                            },
                            field.bottom() - 4.0,
                        ),
                    );
                    let response = ui.place(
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
                                RichText::new(if wrapped_hint {
                                    ""
                                } else if width < 230. {
                                    "Search"
                                } else {
                                    "Search songs, artists, albums..."
                                })
                                .color(p.muted.gamma_multiply(0.75)),
                            ),
                    );
                    if wrapped_hint && self.query.is_empty() {
                        ui.painter().text(
                            edit.left_center(),
                            egui::Align2::LEFT_CENTER,
                            "Search songs, artists,\nalbums...",
                            egui::FontId::proportional(14.0),
                            p.muted.gamma_multiply(0.75),
                        );
                    }
                    if response.gained_focus() {
                        self.lyrics_activity = None;
                    }
                    if response.changed() {
                        self.search_due = Some(Instant::now() + Duration::from_millis(320));
                    }
                    if show_shortcut {
                        ui.painter().rect_filled(trailing, 5, p.high);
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
                    } else if show_clear {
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
                            ui.painter()
                                .circle_filled(trailing.center(), 17.0, p.highest);
                        }
                        studio::material_icon(
                            ui.painter(),
                            trailing.center(),
                            "Close",
                            18.0,
                            p.text,
                        );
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
                    let account_rect = egui::Rect::from_center_size(
                        egui::pos2(row.right() - account_width / 2.0, row.center().y),
                        egui::vec2(
                            account_width,
                            if self.account.is_some() { 38.0 } else { 34.0 },
                        ),
                    );
                    let controls_left = ui.next_widget_position().x;
                    let controls_right = (account_rect.left() - 16.0).max(controls_left);
                    let controls_rect = egui::Rect::from_min_max(
                        egui::pos2(controls_left, row.top()),
                        egui::pos2(controls_right, row.bottom()),
                    );
                    if show_home || stage {
                        let mut controls = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(controls_rect)
                                .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        );
                        controls.spacing_mut().item_spacing.x = 0.0;
                        if show_home {
                            controls.add_space(8.0);
                            if studio::header_button(&mut controls, "⌂", "Home", true, home) {
                                self.header_home(ctx, search_id, home);
                            }
                        }
                        if stage {
                            self.stage_controls(&mut controls);
                        }
                    }
                    let signing_in = self.login.is_some();
                    let account_response = ui.interact(
                        account_rect,
                        egui::Id::new("navigation-account"),
                        if signing_in {
                            egui::Sense::hover()
                        } else {
                            egui::Sense::click()
                        },
                    );
                    let account_title = if self.account.is_some() {
                        "Account settings"
                    } else if signing_in {
                        "Waiting for Google…"
                    } else {
                        "Sign In"
                    };
                    account_response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            !signing_in,
                            account_title,
                        )
                    });
                    let hovered = account_response.hovered() || account_response.has_focus();
                    if let Some(account) = &self.account {
                        let initials: String = account
                            .name
                            .split_whitespace()
                            .take(2)
                            .filter_map(|part| part.chars().next())
                            .flat_map(char::to_uppercase)
                            .collect();
                        ui.painter().rect(
                            account_rect,
                            19,
                            if hovered { p.highest } else { p.selected },
                            egui::Stroke::new(1.5_f32, p.primary.gamma_multiply(0.4)),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().text(
                            account_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            if initials.is_empty() { "?" } else { &initials },
                            egui::FontId::new(13.0, studio::bold_family()),
                            p.on_selected,
                        );
                        if account_response.on_hover_text(account_title).clicked() {
                            self.navigate(ctx, Page::Settings);
                        }
                    } else {
                        ui.painter().rect(
                            account_rect,
                            17,
                            if hovered && !signing_in {
                                p.highest
                            } else {
                                p.high
                            },
                            egui::Stroke::new(1.0_f32, p.outline_variant.gamma_multiply(0.4)),
                            egui::StrokeKind::Inside,
                        );
                        let glyph = account_rect.left_center() + egui::vec2(22.0, 0.0);
                        studio::material_icon(ui.painter(), glyph, "Login", 18.0, p.primary);
                        ui.painter().text(
                            account_rect.left_center() + egui::vec2(38.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            account_title,
                            egui::FontId::new(12.0, studio::bold_family()),
                            p.text,
                        );
                        if account_response.clicked() {
                            self.sign_in(ctx);
                        }
                    }
                }
            });
    }

    fn header_home(&mut self, ctx: &egui::Context, search_id: egui::Id, home: bool) {
        self.query.clear();
        self.search_due = None;
        ctx.memory_mut(|memory| memory.surrender_focus(search_id));
        if !home || self.lyrics_activity.is_some() {
            self.navigate(ctx, Page::Home);
        }
    }

    fn sidebar(&mut self, ctx: &egui::Context, chrome: f32) {
        let p = theme::palette(ctx);
        let compact = self.preferences.collapsed_library;
        let width = ctx.screen_rect().width();
        let width = if compact {
            if width < 750.0 { 84.0 } else { 100.0 }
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
        let target_width = width;
        let width = if self.preferences.desktop.animations {
            ctx.animate_value_with_time(egui::Id::new("library-width"), target_width, 0.20)
        } else {
            target_width
        };
        egui::SidePanel::left("library")
            .exact_width(width * chrome)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.container))
            .show(ctx, |panel| {
                let height = panel.max_rect().height();
                let inset = if compact {
                    egui::vec2(4.0, 6.0)
                } else {
                    egui::Vec2::ZERO
                };
                let ui = &mut studio::motion_panel(
                    panel,
                    egui::vec2(target_width, height),
                    egui::Align2::RIGHT_TOP,
                    inset,
                    chrome,
                );
                if compact {
                    self.navigation_rail(ui);
                } else {
                    self.expanded_library(ui);
                }
            });
    }

    fn home_category_chips(&mut self, ui: &mut egui::Ui) {
        if self.home_chips.is_empty() {
            return;
        }
        let chips = self.home_chips.clone();
        let mut next = None;
        egui::ScrollArea::horizontal()
            .id_salt("home-category-chips")
            .auto_shrink([false, true])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for chip in chips {
                        let selected = self.home_chip.as_ref() == Some(&chip);
                        if studio::expressive_chip(ui, &chip.label, selected) {
                            next = Some(if selected { None } else { Some(chip) });
                        }
                    }
                });
            });
        ui.add_space(12.0);
        if let Some(next) = next {
            if next.is_none() {
                if let Some(previous) = self.home_snapshot.take() {
                    self.home_chip = None;
                    self.pending = None;
                    self.page_request = None;
                    self.page_error = None;
                    self.results = Ok(previous.tracks);
                    self.sections = previous.sections;
                    self.home_chips = previous.chips;
                    self.paging = previous.paging;
                    ui.ctx().request_repaint();
                    return;
                }
            } else if self.home_chip.is_none()
                && self.pending.is_none()
                && let Ok(tracks) = &self.results
            {
                self.home_snapshot = Some(HomeSnapshot {
                    tracks: tracks.clone(),
                    sections: self.sections.clone(),
                    chips: self.home_chips.clone(),
                    paging: self.paging.clone(),
                });
            }
            self.home_chip = next;
            self.load(ui.ctx(), Page::Home);
        }
    }

    fn speed_dial(&mut self, ui: &mut egui::Ui) {
        let mut seen = std::collections::HashSet::new();
        let tracks = self
            .preferences
            .listens
            .iter()
            .map(|entry| &entry.track)
            .chain(&self.preferences.recent_searches)
            .filter(|track| {
                self.preferences.content_filters.allows_track(track)
                    && seen.insert(track.id.as_str())
            })
            .take(18)
            .cloned()
            .collect::<Vec<_>>();
        if tracks.is_empty() {
            return;
        }
        let p = theme::palette(ui.ctx());
        ui.label(RichText::new("Speed dial").size(28.0).color(p.primary));
        ui.add_space(12.0);
        let columns = ((ui.available_width() + 6.0) / 164.0)
            .floor()
            .clamp(2.0, 8.0) as usize;
        let side = ((ui.available_width() - 6.0 * (columns - 1) as f32) / columns as f32).max(40.0);
        let mut selected = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            for row in tracks.chunks(columns) {
                ui.horizontal(|ui| {
                    for track in row {
                        let (rect, response) =
                            ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::click());
                        let cover = track.cover_url();
                        let texture = self.thumbnails.thumbnail(ui, rect, cover.as_deref());
                        studio::artwork_tile(
                            ui,
                            rect,
                            &response,
                            &track.title,
                            texture,
                            false,
                            false,
                            side,
                        );
                        if response.on_hover_text(&track.title).clicked() {
                            selected = Some(track.clone());
                        }
                    }
                });
            }
        });
        ui.add_space(26.0);
        if let Some(track) = selected {
            self.play_track(track);
        }
    }

    fn home_intro(&mut self, ui: &mut egui::Ui) {
        let current = self.current_track.clone();
        let feature = current.clone().or_else(|| {
            self.sections
                .iter()
                .flat_map(|section| &section.items)
                .filter(|item| self.preferences.content_filters.allows(item))
                .find_map(|item| match item {
                    Item::Song(track) => Some(track.clone()),
                    _ => None,
                })
                .or_else(|| {
                    self.results
                        .as_ref()
                        .ok()?
                        .iter()
                        .find(|track| self.preferences.content_filters.allows_track(track))
                        .cloned()
                })
        });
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
        studio::heading(ui, "Listen now", 32.0);
        // egui already adds 4px after the heading; Compose's gap is 18dp.
        ui.add_space(14.0);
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
        studio::heading(ui, "Collection", 20.0);
        ui.add_space(6.0);
        // One explicit row avoids stacking the default inter-widget space
        // between the Kotlin 48dp buttons and their one-pixel dividers.
        let (row, parent) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 50.0), egui::Sense::hover());
        let palette = theme::palette(ui.ctx());
        let stroke = egui::Stroke::new(1.0_f32, palette.outline_variant.gamma_multiply(0.45));
        let width = (row.width() - 6.0) / 3.0;
        ui.painter().hline(row.x_range(), row.top() + 0.5, stroke);
        ui.painter()
            .hline(row.x_range(), row.bottom() - 0.5, stroke);
        for (i, (icon, label, page)) in [
            ("♥", "Liked songs", Page::Liked),
            ("↓", "Downloads", Page::Downloads),
            ("↻", "Cached", Page::Cached),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = egui::Rect::from_min_size(
                row.min + egui::vec2(i as f32 * (width + 3.0), 1.0),
                egui::vec2(width, 48.0),
            );
            let response = ui.interact(rect, parent.id.with(i), egui::Sense::click());
            response
                .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
            let hovered = studio::motion(
                ui.ctx(),
                response.id.with("hover"),
                response.hovered() || response.has_focus(),
                0.15,
            );
            let painter = ui.painter().with_clip_rect(rect);
            painter.rect_filled(rect, 6, palette.primary.gamma_multiply(0.08 * hovered));
            let font = egui::FontId::new(14.0, studio::bold_family());
            let text = painter.layout_no_wrap(label.into(), font, palette.text);
            let left = rect.center().x - (text.size().x + 23.0) * 0.5;
            studio::icon(
                &painter,
                egui::pos2(left + 8.5, rect.center().y),
                icon,
                palette.primary,
            );
            painter.galley(
                egui::pos2(left + 23.0, rect.center().y - text.size().y * 0.5),
                text,
                palette.text,
            );
            if response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                self.navigate(ui.ctx(), page);
            }
        }
    }

    fn home_mix(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let fallback;
        let sections = if self.sections.is_empty() {
            let Ok(tracks) = &self.results else {
                return;
            };
            fallback = [Section {
                title: "Recommendations".into(),
                items: tracks.iter().cloned().map(Item::Song).collect(),
            }];
            fallback.as_slice()
        } else {
            self.sections.as_slice()
        };
        let filters = self.preferences.content_filters;
        let mut selected = None;
        for (index, section) in sections.iter().enumerate() {
            // Keep the unfiltered page and cursors cached; changing preferences is reversible.
            let visible = section
                .items
                .iter()
                .filter(|item| filters.allows(item))
                .collect::<Vec<_>>();
            let items = visible.as_slice();
            if items.is_empty() {
                continue;
            }
            ui.add_space(16.0);
            ui.label(RichText::new(&section.title).size(28.0).color(p.primary));
            ui.add_space(12.0);
            let width = ui.available_width();
            let side = if width >= 840.0 {
                168.0
            } else {
                (width / 4.0).clamp(104.0, 168.0)
            };
            let rows = if items.len() >= 12
                && index == 0
                && items.iter().all(|item| matches!(item, Item::Song(_)))
            {
                3
            } else {
                1
            };
            let key = ui.id().with(("official-home-shelf", index));
            let scroll_target = ui.ctx().data(|data| data.get_temp::<(f32, f32, f64)>(key));
            let now = ui.input(|input| input.time);
            let mut scroll = egui::ScrollArea::horizontal()
                .id_salt(key)
                .auto_shrink([false, true])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
            if let Some((from, to, start)) = scroll_target {
                let fraction = if self.preferences.desktop.animations {
                    ((now - start) / 0.35).clamp(0.0, 1.0) as f32
                } else {
                    1.0
                };
                scroll = scroll.horizontal_scroll_offset(egui::lerp(
                    from..=to,
                    theme::fast_out_slow_in(fraction),
                ));
                if fraction < 1.0 {
                    ui.ctx().request_repaint();
                } else {
                    ui.ctx()
                        .data_mut(|data| data.remove::<(f32, f32, f64)>(key));
                }
            }
            let output=scroll.show(ui,|ui| {
                ui.spacing_mut().item_spacing=egui::vec2(6.0,6.0);
                ui.horizontal(|ui| {
                    for (column,items) in items.chunks(rows).enumerate() {
                        ui.push_id(column,|ui| ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing=egui::vec2(0.0,6.0);
                            for &item in items {
                                let (_,title,_,url)=item.parts();
                                let song_art=match item {Item::Song(track)=>track.cover_url(),_=>None};
                                let artist=item.category()==Category::Artist;
                                let playing=self.active && matches!(item,Item::Song(track) if self.current_track.as_ref().is_some_and(|active|active.id==track.id))
                                    && self.player.as_ref().and_then(|player|player.flag(c"pause"))==Some(false);
                                let (rect,response)=ui.allocate_exact_size(egui::Vec2::splat(side),egui::Sense::click());
                                let texture=self.thumbnails.thumbnail(ui,rect,song_art.as_deref().or(url));
                                studio::artwork_tile(ui,rect,&response,title,texture,artist,playing,side);
                                if response.on_hover_text(title).clicked() {selected=Some(item.clone());}
                            }
                        }));
                    }
                });
            });
            let offset = output.state.offset.x;
            let max = (output.content_size.x - output.inner_rect.width()).max(0.0);
            for (direction, icon, visible) in [
                (-1.0, "ArrowLeft", offset > 1.0),
                (1.0, "ArrowRight", offset < max - 1.0),
            ] {
                if !visible {
                    continue;
                }
                let center = egui::pos2(
                    if direction < 0.0 {
                        output.inner_rect.left() + 28.0
                    } else {
                        output.inner_rect.right() - 28.0
                    },
                    output.inner_rect.center().y,
                );
                let hit = egui::Rect::from_center_size(center, egui::Vec2::splat(40.0));
                let response = ui.interact(hit, key.with(icon), egui::Sense::click());
                ui.painter().circle_filled(center, 20.0, p.selected);
                studio::material_icon(ui.painter(), center, icon, 24.0, p.on_selected);
                if response
                    .on_hover_text(if direction < 0.0 { "Previous" } else { "Next" })
                    .clicked()
                {
                    ui.ctx().data_mut(|data| {
                        data.insert_temp(
                            key,
                            (
                                offset,
                                (offset + direction * width * 0.8).clamp(0.0, max),
                                now,
                            ),
                        )
                    });
                    ui.ctx().request_repaint();
                }
            }
            ui.add_space(24.0);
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
        self.page_request = None;
        self.page_error = None;
        self.paging = Default::default();
        #[cfg(debug_assertions)]
        if std::env::var_os("METROLIST_UI_QA").is_some() {
            return;
        }
        if let Some(category) = category
            && let Page::Search(query) = &self.page
        {
            if let Some((sections, paging)) = self.filter_cache.get(&category) {
                self.filtered_results = Some(Ok(sections.clone()));
                self.paging = paging.clone();
                return;
            }
            let query = query.clone();
            let familiar = self.search_history_ids();
            let agent = self.agent.clone();
            let ctx = ctx.clone();
            let (send, receive) = mpsc::channel();
            self.filter_request = Some(receive);
            std::thread::spawn(move || {
                let result = catalog::search_category(&agent, &query, category).map(|mut page| {
                    search_rank::rank(&mut page.sections, &query, &familiar, false);
                    page
                });
                let _ = send.send(result);
                ctx.request_repaint();
            });
        }
    }

    fn more_metadata_button(&mut self, ui: &mut egui::Ui) {
        let home = self.page == Page::Home;
        if !home && self.search_category.is_none() {
            return;
        }
        let Some(token) = self.paging.next.clone() else {
            return;
        };
        if self.page_request.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Loading more…");
            });
            return;
        }
        if let Some(error) = &self.page_error {
            ui.label(error);
        }
        if ui
            .button(if self.page_error.is_some() {
                "Retry loading more"
            } else {
                "Load more"
            })
            .clicked()
        {
            self.page_error = None;
            let agent = self.agent.clone();
            let ctx = ui.ctx().clone();
            let (send, receive) = mpsc::channel();
            self.page_request = Some(receive);
            std::thread::spawn(move || {
                let _ = send.send(catalog::more_metadata(&agent, home, &token));
                ctx.request_repaint();
            });
        }
    }

    fn catalog_view(&mut self, ui: &mut egui::Ui) {
        if let Page::Search(query) = &self.page {
            let query = query.clone();
            self.kotlin_search_results(ui, &query);
            return;
        }
        let p = theme::palette(ui.ctx());
        if self.pending.is_some() {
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
                            if !self.preferences.content_filters.allows(item) {
                                return false;
                            }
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
                                    self.room.guest(),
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
                self.play_track(track);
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

    fn online_playlist_page(&mut self, ui: &mut egui::Ui, id: &str, title: &str) {
        if self.pending.is_some() {
            ui.vertical_centered(|ui| {
                ui.add(egui::Spinner::new().size(40.0));
                ui.add_space(16.0);
                ui.label("Loading playlist…");
            });
            return;
        }
        let tracks = match &self.results {
            Ok(tracks) => tracks,
            Err(error) => {
                studio::heading(ui, "Failed to load playlist", 16.0);
                ui.label(error);
                if ui.button("Retry").clicked() {
                    self.load(ui.ctx(), self.page.clone());
                }
                return;
            }
        };
        let tracks = tracks
            .iter()
            .filter(|track| self.preferences.content_filters.allows_track(track))
            .cloned()
            .collect::<Vec<_>>();
        let p = theme::palette(ui.ctx());
        let has_songs = !tracks.is_empty();
        let count = tracks.len();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            let (cover, _) = ui.allocate_exact_size(egui::Vec2::splat(104.0), egui::Sense::hover());
            // Account playlist metadata does not retain album art or author.
            // Use the actual Compose placeholder instead of borrowing a song cover.
            ui.painter().rect_filled(cover, 9, p.high);
            studio::queue_mark(ui.painter(), cover.center(), 1.7, p.muted);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                studio::eyebrow(ui, "YOUTUBE MUSIC");
                let text = RichText::new(title)
                    .family(studio::bold_family())
                    .size(32.0);
                ui.add(egui::Label::new(text).truncate());
                ui.label(
                    RichText::new(format!(
                        "{count} {}",
                        if count == 1 { "track" } else { "tracks" }
                    ))
                    .color(p.muted),
                );
            });
        });
        ui.add_space(20.0);
        #[derive(Clone, Copy)]
        enum Start {
            Ordered,
            Shuffled,
            Download,
        }
        let mut start = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if studio::playlist_toolbar_button(ui, "Play", "▶", has_songs, true).clicked() {
                start = Some(Start::Ordered);
            }
            if studio::playlist_toolbar_button(ui, "Shuffle", "shuffle", has_songs, false).clicked()
            {
                start = Some(Start::Shuffled);
            }
            let more = studio::icon_button(ui, "•••", "Playlist actions", has_songs);
            egui::Popup::menu(&more).show(|ui| {
                if ui
                    .add_enabled(
                        has_songs && self.download_job.is_none(),
                        egui::Button::new("Download all"),
                    )
                    .clicked()
                {
                    start = Some(Start::Download);
                    ui.close();
                }
            });
        });
        ui.add_space(12.0);
        studio::rule(ui);
        if !has_songs {
            ui.centered_and_justified(|ui| ui.label("This playlist is empty"));
            return;
        }
        ui.add_space(12.0);
        let playing = self.active
            && self
                .player
                .as_ref()
                .and_then(|player| player.flag(c"pause"))
                == Some(false);
        let mut play = None;
        let mut track_action = None;
        ui.spacing_mut().item_spacing.y = 2.0;
        egui::ScrollArea::vertical()
            .id_salt(("online-playlist", id))
            .show_rows(ui, 64.0, count, |ui, visible| {
                for index in visible {
                    let track = &tracks[index];
                    let row_id = ui.id().with((index, &track.id));
                    let active = playing
                        && self
                            .current_track
                            .as_ref()
                            .is_some_and(|current| current.id == track.id);
                    match search_ui::search_row(
                        ui,
                        row_id,
                        &Item::Song(track.clone()),
                        active,
                        &mut self.thumbnails,
                        &self.preferences,
                        self.download_job.is_some(),
                        self.room.guest(),
                    ) {
                        Some(search_ui::SearchAction::Open(_)) => play = Some(index),
                        Some(search_ui::SearchAction::Track(action)) => track_action = Some(action),
                        None => {}
                    }
                }
            });
        if let Some(action) = track_action {
            self.track_action(action);
        } else if let Some(index) = play {
            let tracks = tracks.clone();
            self.play_collection_at(&tracks, index);
        } else if let Some(start) = start {
            let mut tracks = tracks.clone();
            match start {
                Start::Ordered => self.play_collection_at(&tracks, 0),
                Start::Shuffled => {
                    for end in (1..tracks.len()).rev() {
                        let mut bytes = [0_u8; 8];
                        if getrandom::fill(&mut bytes).is_ok() {
                            let index = (u64::from_ne_bytes(bytes) % (end as u64 + 1)) as usize;
                            tracks.swap(index, end);
                        }
                    }
                    self.play_collection_at(&tracks, 0);
                }
                Start::Download => self.download_queue.extend(tracks),
            }
        }
    }

    fn local_playlist_header(&mut self, ui: &mut egui::Ui, playlist: &library::Playlist) {
        let p = theme::palette(ui.ctx());
        let has_songs = !playlist.tracks.is_empty();
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(24, 20))
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 104.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 18.0;
                        let (cover, _) =
                            ui.allocate_exact_size(egui::Vec2::splat(104.0), egui::Sense::hover());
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
                                    let offset = egui::vec2(
                                        (index % 2) as f32 * 52.0,
                                        (index / 2) as f32 * 52.0,
                                    );
                                    let tile = egui::Rect::from_min_size(
                                        cover.min + offset,
                                        egui::Vec2::splat(52.0),
                                    );
                                    let corners = egui::CornerRadius {
                                        nw: if index == 0 { 9 } else { 0 },
                                        ne: if index == 1 { 9 } else { 0 },
                                        sw: if index == 2 { 9 } else { 0 },
                                        se: if index == 3 { 9 } else { 0 },
                                    };
                                    if let Some(texture) =
                                        self.thumbnails.thumbnail(ui, tile, Some(url))
                                    {
                                        studio::rounded_artwork(ui, tile, texture, corners);
                                    }
                                }
                            } else if let Some(url) = art.first()
                                && let Some(texture) =
                                    self.thumbnails.thumbnail(ui, cover, Some(url))
                            {
                                studio::rounded_artwork(ui, cover, texture, 9);
                            }
                        }
                        let width = ui.available_width().max(24.0);
                        ui.vertical(|ui| {
                            ui.set_width(width);
                            ui.spacing_mut().item_spacing.y = 5.0;
                            studio::eyebrow(ui, "LOCAL PLAYLIST");
                            let mut title = egui::text::LayoutJob::single_section(
                                playlist.name.clone(),
                                egui::TextFormat::simple(
                                    egui::FontId::new(32.0, studio::bold_family()),
                                    p.text,
                                ),
                            );
                            title.wrap.max_width = width;
                            title.wrap.max_rows = 2;
                            title.wrap.break_anywhere = true;
                            ui.add(egui::Label::new(title))
                                .on_hover_text(&playlist.name);
                            let count = playlist.tracks.len();
                            ui.label(
                                RichText::new(format!(
                                    "{count} {}",
                                    if count == 1 { "track" } else { "tracks" }
                                ))
                                .size(14.0)
                                .color(p.muted),
                            );
                        });
                    },
                );
            });
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(24, 0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if studio::playlist_toolbar_button(ui, "Play", "▶", has_songs, true).clicked()
                    {
                        self.play_collection_at(&playlist.tracks, 0);
                    }
                    if studio::playlist_toolbar_button(ui, "Shuffle", "shuffle", has_songs, false)
                        .clicked()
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
                        if ui.button("Edit name and cover").clicked() {
                            self.playlist_editor = Some(PlaylistEditor {
                                id: Some(playlist.id.clone()),
                                name: playlist.name.clone(),
                                request_focus: true,
                                cover: playlist.cover.clone(),
                                ..Default::default()
                            });
                            ui.close();
                        }
                        if ui.button("Delete").clicked() {
                            self.playlist_delete =
                                Some((playlist.id.clone(), playlist.name.clone()));
                            ui.close();
                        }
                    });
                });
                ui.add_space(12.0);
                studio::rule(ui);
            });
    }

    fn local_playlist_tracks(&mut self, ui: &mut egui::Ui, playlist: &library::Playlist) {
        let p = theme::palette(ui.ctx());
        if playlist.tracks.is_empty() {
            ui.with_layout(
                egui::Layout::centered_and_justified(egui::Direction::TopDown),
                |ui| {
                    ui.vertical_centered(|ui| {
                        let (icon, _) =
                            ui.allocate_exact_size(egui::Vec2::splat(64.0), egui::Sense::hover());
                        let painter = ui.painter();
                        let center = icon.center();
                        let note = painter.with_clip_rect(icon);
                        studio::icon(&note, center, "note", p.muted.gamma_multiply(0.35));
                        painter.line_segment(
                            [
                                center + egui::vec2(-12.0, -12.0),
                                center + egui::vec2(12.0, 12.0),
                            ],
                            egui::Stroke::new(2.7_f32, p.muted.gamma_multiply(0.35)),
                        );
                        ui.add_space(16.0);
                        studio::heading(ui, "This playlist is empty", 16.0);
                        ui.label(
                            RichText::new("Add songs from search, cache, or downloads.")
                                .size(14.0)
                                .color(p.muted),
                        );
                    });
                },
            );
            return;
        }

        let playing = self.active
            && self
                .player
                .as_ref()
                .and_then(|player| player.flag(c"pause"))
                == Some(false);
        let mut play = None;
        let mut action = None;
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                egui::ScrollArea::vertical()
                    .id_salt(("local-playlist-tracks", &playlist.id))
                    .auto_shrink([false, false])
                    .show_rows(ui, 60.0, playlist.tracks.len(), |ui, visible| {
                        for index in visible {
                            let track = &playlist.tracks[index];
                            let active = playing
                                && self
                                    .current_track
                                    .as_ref()
                                    .is_some_and(|current| current.id == track.id);
                            let (_, row) =
                                ui.allocate_space(egui::vec2(ui.available_width(), 60.0));
                            let response = ui.interact(
                                row,
                                ui.id().with(("local-playlist-track", index)),
                                egui::Sense::click(),
                            );
                            response.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    true,
                                    &track.title,
                                )
                            });
                            let popup_id = response.id.with("playlist-track-actions");
                            let over = ui.rect_contains_pointer(row) || response.has_focus();
                            let menu_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
                            let hover =
                                studio::motion(ui.ctx(), response.id.with("hover"), over, 0.15);
                            let selected =
                                studio::motion(ui.ctx(), response.id.with("playing"), active, 0.15);
                            let reveal = studio::motion(
                                ui.ctx(),
                                response.id.with("actions"),
                                over || menu_open,
                                0.15,
                            );
                            if response
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                play = Some(index);
                            }
                            ui.painter().rect_filled(
                                row,
                                10,
                                p.background
                                    .lerp_to_gamma(p.highest, hover)
                                    .lerp_to_gamma(p.selected, selected * 0.45),
                            );

                            let left = row.left() + 12.0;
                            let right = row.right() - 12.0;
                            let center_y = row.center().y;
                            ui.painter().text(
                                egui::pos2(left, center_y),
                                egui::Align2::LEFT_CENTER,
                                index + 1,
                                if active {
                                    egui::FontId::new(12.0, studio::bold_family())
                                } else {
                                    egui::FontId::proportional(12.0)
                                },
                                if active {
                                    p.primary
                                } else {
                                    p.muted.gamma_multiply(0.6)
                                },
                            );
                            let cover = egui::Rect::from_min_size(
                                egui::pos2(left + 28.0, row.top() + 8.0),
                                egui::Vec2::splat(44.0),
                            );
                            ui.painter().rect_filled(cover, 8, p.high);
                            if let Some(texture) =
                                self.thumbnails
                                    .thumbnail(ui, cover, track.cover_url().as_deref())
                            {
                                studio::rounded_artwork(ui, cover, texture, 8);
                            } else {
                                studio::icon(
                                    ui.painter(),
                                    cover.center(),
                                    "note",
                                    p.muted.gamma_multiply(0.45),
                                );
                            }
                            if active {
                                ui.painter().rect_filled(
                                    cover,
                                    8,
                                    egui::Color32::from_black_alpha(112),
                                );
                                let time = if self.preferences.desktop.animations {
                                    ui.input(|input| input.time) as f32
                                } else {
                                    0.0
                                };
                                for (bar, offset) in [-6.0, 0.0, 6.0].into_iter().enumerate() {
                                    let height =
                                        5.0 + (time * 7.0 + bar as f32 * 1.7).sin().abs() * 13.0;
                                    ui.painter().rect_filled(
                                        egui::Rect::from_center_size(
                                            cover.center() + egui::vec2(offset, 0.0),
                                            egui::vec2(3.0, height),
                                        ),
                                        2,
                                        p.primary,
                                    );
                                }
                                if self.preferences.desktop.animations {
                                    ui.ctx().request_repaint();
                                }
                            }
                            let controls = 36.0 * 4.0;
                            let duration = track.duration_ms.map_or_else(
                                || "—".to_owned(),
                                |ms| format_time(ms as f64 / 1000.0),
                            );
                            let duration_right = right - 8.0 - controls * reveal;
                            let duration_font = egui::FontId::proportional(12.0);
                            let duration_tint = p.muted.gamma_multiply(0.70);
                            let duration_galley =
                                ui.painter()
                                    .layout_no_wrap(duration, duration_font, duration_tint);
                            let title_left = cover.right() + 14.0;
                            let title_right =
                                (duration_right - duration_galley.size().x - 8.0).max(title_left);
                            let row_text = egui::Rect::from_min_max(
                                egui::pos2(title_left, row.top()),
                                egui::pos2(title_right, row.bottom()),
                            );
                            ui.painter().galley(
                                egui::pos2(
                                    duration_right - duration_galley.size().x,
                                    center_y - duration_galley.size().y / 2.0,
                                ),
                                duration_galley,
                                duration_tint,
                            );
                            for (text, size, tint, dy) in [
                                (
                                    track.title.as_str(),
                                    16.0,
                                    if active { p.primary } else { p.text },
                                    -8.0,
                                ),
                                (track.artist.as_str(), 12.0, p.muted, 8.0),
                            ] {
                                let font = if size == 16.0 {
                                    egui::FontId::new(size, studio::bold_family())
                                } else {
                                    egui::FontId::proportional(size)
                                };
                                let mut label = egui::text::LayoutJob::single_section(
                                    text.to_owned(),
                                    egui::TextFormat::simple(font, tint),
                                );
                                label.wrap.max_width = row_text.width();
                                label.wrap.max_rows = 1;
                                label.wrap.break_anywhere = true;
                                let galley = ui.painter().layout_job(label);
                                ui.painter().with_clip_rect(row_text).galley(
                                    egui::pos2(title_left, center_y + dy - galley.size().y / 2.0),
                                    galley,
                                    tint,
                                );
                            }
                            if reveal > 0.0 {
                                let full = egui::Rect::from_min_size(
                                    egui::pos2(right - controls, center_y - 18.0),
                                    egui::vec2(controls, 36.0),
                                );
                                let clip = egui::Rect::from_min_max(
                                    egui::pos2(right - reveal * controls, full.top()),
                                    full.max,
                                );
                                let mut buttons = ui.new_child(
                                    egui::UiBuilder::new()
                                        .id_salt(("track-controls", index))
                                        .max_rect(full)
                                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                                );
                                buttons.set_clip_rect(ui.clip_rect().intersect(clip));
                                buttons.set_opacity(reveal);
                                buttons.spacing_mut().item_spacing.x = 0.0;
                                let downloaded = self
                                    .preferences
                                    .downloads
                                    .iter()
                                    .any(|item| item.track.id == track.id);
                                let (glyph, label) = if downloaded {
                                    ("download-complete", "Downloaded")
                                } else {
                                    ("↓", "Download")
                                };
                                if studio::action(&mut buttons, "▶", "Play track").clicked() {
                                    play = Some(index);
                                }
                                if studio::icon_button(
                                    &mut buttons,
                                    glyph,
                                    label,
                                    !downloaded && self.download_job.is_none(),
                                )
                                .clicked()
                                {
                                    action = Some(TrackAction::Download(track.clone()));
                                }
                                if studio::action(&mut buttons, "trash", "Remove from playlist")
                                    .clicked()
                                {
                                    action = Some(TrackAction::RemoveFromPlaylist(
                                        playlist.id.clone(),
                                        track.id.clone(),
                                    ));
                                }
                                let more = studio::action(&mut buttons, "•••", "More actions");
                                egui::Popup::menu(&more).id(popup_id).show(|ui| {
                                    if ui.button("Add to playlist").clicked() {
                                        action = Some(TrackAction::AddToPlaylist(track.clone()));
                                        ui.close();
                                    }
                                    if ui.button("Add to queue").clicked() {
                                        action = Some(TrackAction::Enqueue(track.clone()));
                                        ui.close();
                                    }
                                    if self.room.guest() && ui.button("Suggest to host").clicked() {
                                        action = Some(TrackAction::Suggest(track.clone()));
                                        ui.close();
                                    }
                                    if downloaded && ui.button("Remove download").clicked() {
                                        action = Some(TrackAction::Undownload(track.id.clone()));
                                        ui.close();
                                    }
                                });
                            }
                        }
                    });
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
            TrackAction::Suggest(track) => self.room.suggest(&track),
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

    fn toggle_queue_panel(&mut self, ctx: &egui::Context) {
        self.queue_open = !self.queue_open;
        if self.queue_open && ctx.screen_rect().width() < 1500.0 {
            self.lyrics_activity = None;
        }
    }

    fn toggle_lyrics_panel(&mut self, ctx: &egui::Context) {
        self.lyrics_activity = self.lyrics_activity.is_none().then(Instant::now);
        if self.lyrics_activity.is_some() && ctx.screen_rect().width() < 1500.0 {
            self.queue_open = false;
            self.preferences.show_now_playing = false;
        }
    }

    fn lyrics_page(&mut self, ui: &mut egui::Ui, chrome: f32, drawer: bool) {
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
        let offset = self.lyrics_offset + self.preferences.desktop.offset_ms / 1000.0;
        let action = lyrics::view(
            ui,
            self.lyrics.as_ref(),
            self.lyrics_pending.is_some(),
            title,
            artist,
            self.theme.accent(),
            (position, offset, chrome),
            &self.preferences.desktop,
            drawer,
        );
        if action.close {
            self.lyrics_activity = None;
        }
        if action.resync {
            match &self.lyrics {
                Some(Ok(lyrics::Lyrics::Synced(lines))) => {
                    self.lyrics_offset = lyrics::sync_offset(lines, position, offset)
                        - self.preferences.desktop.offset_ms / 1000.0;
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
            self.seek((position - offset).max(0.0));
        }
    }

    fn seek(&mut self, position: f64) {
        if !self.room.guest() {
            self.seek_local(position);
        }
    }
    fn seek_local(&mut self, position: f64) {
        if let Some(player) = &self.player
            && let Err(error) = player.command(&["seek", &position.to_string(), "absolute+exact"])
        {
            self.playback_status = error;
        }
    }

    fn toggle_playback(&mut self) {
        if self.room.guest() {
            return;
        }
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
        let modal_open = self.room.proposed.is_some()
            || self.backup.confirming()
            || self.shortcuts_open
            || self.playlist_editor.is_some()
            || self.playlist_picker.is_some()
            || self.playlist_delete.is_some();
        if !modal_open
            && ctx.input_mut(|input| {
                !input.modifiers.alt
                    && !input.modifiers.shift
                    && (input.consume_key(egui::Modifiers::COMMAND, egui::Key::K)
                        || input.consume_key(egui::Modifiers::COMMAND, egui::Key::F))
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
            memory.has_focus(search)
                || memory.has_focus(egui::Id::new("settings-search"))
                || memory.has_focus(egui::Id::new("library-filter"))
                || ["room-name", "room-code", "room-server"]
                    .iter()
                    .any(|id| memory.has_focus(egui::Id::new(*id)))
                || memory.has_focus(egui::Id::new("local-file-path"))
        });
        if !typing
            && self.lyrics_activity.is_some()
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.lyrics_activity = None;
        }
        if !typing {
            self.desktop_keys(ctx);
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
            player.command(&[
                "set",
                "speed",
                &(self.preferences.desktop.speed / 100.0).to_string(),
            ])?;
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
        #[cfg(debug_assertions)]
        if std::env::var_os("METROLIST_UI_QA").is_some() {
            self.current = Some(track.title.clone());
            self.current_track = Some(track);
            return true;
        }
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
        if self.room.requires_approval(&track) {
            self.room.proposed = Some(track);
            return false;
        }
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
        if self.room.guest() {
            return;
        }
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
        if self.room.guest() {
            return;
        }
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
        if self.room.guest() {
            self.library_status = Some("Leave Listen Together to play local files".into());
            return;
        }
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
                    if self.preferences.desktop.history
                        && self.playback_started.is_none()
                        && let Some(track) = self.current_track.clone()
                    {
                        self.preferences
                            .listens
                            .push_front(desktop_options::Listen::new(track));
                        self.preferences.listens.truncate(2000);
                    }
                    self.playback_started = Some(Instant::now());
                    self.playback_status.clear();
                }
                PlaybackEvent::Finished => {
                    self.active = false;
                    self.playback_started = None;
                    self.playback_status = "Playback finished.".into();
                    if self.room.guest() {
                        continue;
                    }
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

    fn right_player_panel(&mut self, ctx: &egui::Context, progress: f32) {
        let p = theme::palette(ctx);
        let viewport_width = ctx.screen_rect().width();
        let width = (viewport_width * 0.25)
            .clamp(280.0, 400.0)
            .min(viewport_width * 0.53);
        egui::SidePanel::right("right-player-panel")
            .exact_width(width * progress)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(p.background)
                    .corner_radius(16)
                    .outer_margin(egui::Margin::symmetric(4, 4)),
            )
            .show(ctx, |panel| {
                let edge = panel.max_rect();
                let ui = &mut studio::motion_panel(
                    panel,
                    egui::vec2(width, edge.height()),
                    egui::Align2::LEFT_TOP,
                    egui::Vec2::ZERO,
                    progress,
                );
                ui.spacing_mut().item_spacing.y = 0.0;
                let can_show_info = self.current.is_some() && viewport_width >= 900.0;
                let queue = self.queue_open || !can_show_info;
                let mode = studio::motion(ctx, ui.id().with("right-player-tab"), queue, 0.17);
                let (header, _) =
                    ui.allocate_exact_size(egui::vec2(width, 48.0), egui::Sense::hover());
                let tab_width = (header.width() - 47.0) * 0.5;
                let group = egui::Rect::from_min_size(
                    header.min + egui::vec2(9.0, 6.0),
                    egui::vec2(tab_width * 2.0, 36.0),
                );
                ui.painter().rect_filled(group, 18, p.container);
                let indicator = egui::Rect::from_center_size(
                    egui::pos2(group.left() + tab_width * (0.5 + mode), group.center().y),
                    egui::vec2(tab_width - 4.0, 32.0),
                );
                ui.painter().rect_filled(indicator, 16, p.selected);
                let muted = p.muted.gamma_multiply(0.38);
                for (index, label, enabled) in
                    [(0, "Now playing", can_show_info), (1, "Queue", true)]
                {
                    let tab = egui::Rect::from_min_size(
                        group.min + egui::vec2(tab_width * index as f32, 0.0),
                        egui::vec2(tab_width, group.height()),
                    );
                    let active = queue == (index == 1);
                    let response = ui.interact(
                        tab,
                        ui.id().with(("right-player-tab", index)),
                        if enabled {
                            egui::Sense::click()
                        } else {
                            egui::Sense::hover()
                        },
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, active, label)
                    });
                    let hover = studio::motion(
                        ctx,
                        response.id.with("hover"),
                        response.hovered() || response.has_focus(),
                        0.15,
                    );
                    if enabled && hover > 0.0 {
                        ui.painter().rect_filled(
                            tab.shrink(2.0),
                            16,
                            p.high.gamma_multiply(0.25 * hover),
                        );
                    }
                    ui.painter().text(
                        tab.center(),
                        egui::Align2::CENTER_CENTER,
                        label,
                        egui::FontId::proportional(14.0),
                        if !enabled {
                            muted
                        } else if active {
                            p.on_selected
                        } else {
                            p.muted
                        },
                    );
                    if enabled && response.clicked() {
                        self.queue_open = index == 1;
                        if !self.queue_open {
                            self.preferences.show_now_playing = true;
                        }
                    }
                }
                let end = header.right_top() - egui::vec2(4.0, 0.0);
                let dismiss = egui::Rect::from_center_size(
                    egui::pos2(end.x - 15.5, header.center().y),
                    egui::Vec2::splat(31.0),
                );
                let close = ui.interact(
                    dismiss,
                    ui.id().with("close-right-player"),
                    egui::Sense::click(),
                );
                close.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Close player panel")
                });
                if close.hovered() || close.has_focus() {
                    ui.painter().circle_filled(dismiss.center(), 15.5, p.high);
                }
                studio::material_icon(ui.painter(), dismiss.center(), "Close", 16.0, p.text);
                if close.on_hover_text("Close player panel").clicked() {
                    self.preferences.show_now_playing = false;
                    self.queue_open = false;
                }
                let opacity = if queue { mode } else { 1.0 - mode };
                ui.scope(|ui| {
                    ui.multiply_opacity(opacity);
                    if queue {
                        self.right_queue_content(ui);
                    } else {
                        self.right_now_playing_content(ui);
                    }
                });
            });
    }

    fn right_queue_content(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let current = self.current_track.clone();
        let current_count = usize::from(current.is_some());
        ui.add_space(12.0);
        let count = self.queue.len() + current_count;
        let millis: u64 = self
            .queue
            .iter()
            .filter_map(|entry| entry.track.duration_ms)
            .sum::<u64>()
            .saturating_add(
                current
                    .as_ref()
                    .and_then(|track| track.duration_ms)
                    .unwrap_or(0),
            );
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.vertical(|ui| {
                studio::heading(ui, "Queue", 21.0);
                ui.label(
                    RichText::new(format!(
                        "{count} tracks · {}",
                        format_time(millis as f64 / 1000.0)
                    ))
                    .size(12.0)
                    .color(p.muted),
                );
            });
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            if studio::expressive_chip(ui, "Shuffle", self.preferences.shuffle)
                && !self.search_playback
            {
                self.preferences.shuffle = !self.preferences.shuffle;
            }
            if studio::expressive_chip(
                ui,
                self.preferences.repeat.label(),
                self.preferences.repeat != Repeat::Off,
            ) {
                self.preferences.repeat = self.preferences.repeat.next();
            }
        });
        ui.add_space(12.0);
        if self.queue.is_empty() && current.is_none() {
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                ui.label(RichText::new("Add a track to play it next.").color(p.muted));
            });
            return;
        }
        let mut selected = None;
        let mut reorder = None;
        let drag_id = ui.id().with("right-queue-drag");
        let ctx = ui.ctx().clone();
        let pointer_y = ctx.input(|input| input.pointer.interact_pos().map(|pos| pos.y));
        // Keep the press origin: Response::drag_delta reports only this frame's motion.
        let drag_state = ctx.data(|data| data.get_temp::<(usize, f32, f32)>(drag_id));
        let dragging = drag_state.map(|(index, origin, last_offset)| {
            (index, pointer_y.map_or(last_offset, |y| y - origin))
        });
        let queue_len = self.queue.len();
        let to_index = |from: usize, offset: f32| {
            (from as f32 + offset / 64.0)
                .round()
                .clamp(0.0, queue_len.saturating_sub(1) as f32) as usize
        };
        let mut apply_action =
            |index: Option<usize>, action: (bool, bool, Option<egui::Response>)| {
                if action.0 {
                    selected = Some((index, true));
                }
                if action.1 {
                    selected = Some((index, false));
                }
                if let (Some(index), Some(handle)) = (index, action.2) {
                    if handle.drag_started() || handle.dragged() {
                        let prior = drag_state.filter(|(from, _, _)| *from == index);
                        let origin = prior.map(|(_, origin, _)| origin).or_else(|| {
                            ctx.input(|input| input.pointer.press_origin().map(|pos| pos.y))
                        });
                        if let Some(origin) = origin {
                            let offset = pointer_y
                                .map_or(prior.map_or(0.0, |(_, _, last)| last), |y| y - origin);
                            ctx.data_mut(|data| data.insert_temp(drag_id, (index, origin, offset)));
                        }
                    }
                    if handle.drag_stopped() {
                        if let Some((_, offset)) = dragging.filter(|(from, _)| *from == index) {
                            reorder = Some((index, to_index(index, offset)));
                        }
                        ctx.data_mut(|data| data.remove::<(usize, f32, f32)>(drag_id));
                    }
                }
            };
        egui::ScrollArea::vertical()
            .id_salt("right-queue-list")
            .auto_shrink([false, false])
            .show_rows(ui, 64.0, queue_len + current_count, |ui, range| {
                let mut foreground = None;
                for row in range {
                    let playing = row < current_count;
                    let index = row.saturating_sub(current_count);
                    let track = if playing {
                        current.clone()
                    } else {
                        self.queue.get(index).map(|entry| entry.track.clone())
                    };
                    let Some(track) = track else { continue };
                    let (slot, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 64.0),
                        egui::Sense::hover(),
                    );
                    let mut offset = 0.0;
                    if let Some((from, delta)) = dragging
                        && !playing
                    {
                        if index == from {
                            foreground =
                                Some((row, index, track, slot.translate(egui::vec2(0.0, delta))));
                            continue;
                        }
                        let target = to_index(from, delta);
                        if from < index && index <= target {
                            offset = -64.0;
                        } else if target <= index && index < from {
                            offset = 64.0;
                        }
                    }
                    let rect = slot.translate(egui::vec2(0.0, offset));
                    let action = ui
                        .push_id(row, |ui| {
                            self.right_player_row(ui, &track, true, playing, false, Some(rect))
                        })
                        .inner;
                    apply_action((!playing).then_some(index), action);
                }
                if let Some((row, index, track, rect)) = foreground {
                    let action = ui
                        .push_id(row, |ui| {
                            self.right_player_row(ui, &track, true, false, true, Some(rect))
                        })
                        .inner;
                    apply_action(Some(index), action);
                }
            });
        // A source that scrolled out of the virtual list cannot receive its
        // release response. Do not leave a stale drag in that case.
        if dragging.is_some() && !ctx.input(|input| input.pointer.any_down()) {
            ctx.data_mut(|data| data.remove::<(usize, f32, f32)>(drag_id));
        }
        if let Some((index, play)) = selected {
            if let Some(index) = index {
                if let Some(track) = self.queue.remove(index)
                    && play
                {
                    self.play_track(track.track);
                }
            } else if play {
                self.seek(0.0);
            }
        } else if let Some((from, to)) = reorder
            && from != to
            && let Some(entry) = self.queue.remove(from)
        {
            self.queue.insert(to, entry);
        }
    }

    fn right_now_playing_content(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let current = self.current_track.clone();
        let title = self.current.clone().unwrap_or_default();
        egui::ScrollArea::vertical()
            .id_salt("right-playing-info")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::same(16))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        let art = current.as_ref().and_then(|track| track.artwork.as_deref());
                        let (rect, _) = ui.allocate_exact_size(
                            egui::Vec2::splat(ui.available_width()),
                            egui::Sense::hover(),
                        );
                        if let Some(texture) = self.album_art.texture_for(art) {
                            studio::rounded_artwork(ui, rect, texture, 9);
                        } else {
                            ui.painter().rect_filled(rect, 9, p.selected);
                            studio::material_icon(
                                ui.painter(),
                                rect.center(),
                                "MusicNote",
                                48.0,
                                p.on_selected,
                            );
                        }
                        ui.add_space(16.0);
                        ui.label(
                            RichText::new(&title)
                                .font(egui::FontId::new(22.0, studio::bold_family())),
                        );
                        if let Some(track) = &current {
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&track.artist).size(14.0).color(p.muted),
                                )
                                .truncate(),
                            );
                        }
                        ui.add_space(20.0);
                        studio::rule(ui);
                        ui.add_space(16.0);
                        studio::eyebrow(ui, "ABOUT THE ARTIST");
                        ui.add_space(12.0);
                        if let Some(track) = &current
                            && !track.artist.is_empty()
                        {
                            egui::Frame::new()
                                .corner_radius(16)
                                .fill(p.high.gamma_multiply(0.6))
                                .inner_margin(egui::Margin::same(14))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let (badge, _) = ui.allocate_exact_size(
                                            egui::Vec2::splat(52.0),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().circle_filled(badge.center(), 26.0, p.highest);
                                        studio::material_icon(
                                            ui.painter(),
                                            badge.center(),
                                            "Person",
                                            28.0,
                                            p.muted.gamma_multiply(0.5),
                                        );
                                        ui.add_space(12.0);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&track.artist).size(14.0).strong(),
                                            )
                                            .truncate(),
                                        );
                                    });
                                });
                        } else {
                            ui.vertical_centered(|ui| {
                                ui.add_space(16.0);
                                ui.label(
                                    RichText::new("Artist info unavailable")
                                        .size(12.0)
                                        .color(p.muted),
                                );
                                ui.add_space(16.0);
                            });
                        }
                        if !self.queue.is_empty() {
                            ui.add_space(16.0);
                            studio::rule(ui);
                            ui.add_space(12.0);
                            studio::eyebrow(ui, "UP NEXT");
                            ui.add_space(8.0);
                            let mut selected = None;
                            for index in 0..self.queue.len().min(5) {
                                let track = self.queue[index].track.clone();
                                if ui
                                    .push_id(index, |ui| {
                                        self.right_player_row(ui, &track, false, false, false, None)
                                    })
                                    .inner
                                    .0
                                {
                                    selected = Some(index);
                                }
                            }
                            if let Some(index) = selected
                                && let Some(track) = self.queue.remove(index)
                            {
                                self.play_track(track.track);
                            }
                        }
                        if let Some(track) = current {
                            ui.add_space(16.0);
                            if studio::dialog_button(ui, "Add to playlist", true, false).clicked() {
                                self.playlist_picker = Some(track);
                            }
                        }
                        ui.add_space(8.0);
                    });
            });
    }

    fn right_player_row(
        &mut self,
        ui: &mut egui::Ui,
        track: &Track,
        queue: bool,
        playing: bool,
        dragging: bool,
        slot: Option<egui::Rect>,
    ) -> (bool, bool, Option<egui::Response>) {
        let p = theme::palette(ui.ctx());
        let rect = slot.unwrap_or_else(|| {
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 46.0), egui::Sense::hover())
                .0
        });
        let row = if queue {
            rect.shrink2(egui::vec2(8.0, 2.0))
        } else {
            rect
        };
        if !dragging && !ui.is_rect_visible(row) {
            return (false, false, None);
        }
        let hovered = ui.rect_contains_pointer(row);
        let tint = studio::motion(ui.ctx(), ui.id().with("queue-row-hover"), hovered, 0.16);
        if playing || dragging {
            ui.painter()
                .rect_filled(row, 10, p.selected.gamma_multiply(0.45));
        } else if tint > 0.0 {
            ui.painter()
                .rect_filled(row, 10, p.highest.gamma_multiply(tint));
        }
        let art_size = if queue { 48.0 } else { 38.0 };
        let art_x = row.left() + if queue { 44.0 } else { 0.0 };
        let art = egui::Rect::from_min_size(
            egui::pos2(art_x, row.center().y - art_size * 0.5),
            egui::Vec2::splat(art_size),
        );
        let url = track.cover_url();
        if let Some(texture) = self.thumbnails.thumbnail(ui, art, url.as_deref()) {
            studio::rounded_artwork(ui, art, texture, 6);
        } else {
            ui.painter().rect_filled(art, 8, p.high);
            studio::material_icon(
                ui.painter(),
                art.center(),
                "MusicNote",
                if queue { 20.0 } else { 18.0 },
                p.muted.gamma_multiply(if queue { 0.4 } else { 0.5 }),
            );
        }
        if playing {
            ui.painter()
                .rect_filled(art, 8, egui::Color32::from_black_alpha(115));
            let animate = self.active && ui.ctx().style().animation_time > 0.0;
            let time = if animate {
                ui.ctx().request_repaint_after(Duration::from_millis(40));
                ui.input(|input| input.time) as f32
            } else {
                0.0
            };
            for (index, x) in [-6.0, 0.0, 6.0].into_iter().enumerate() {
                let height = if animate {
                    18.0 * (0.15 + 0.85 * (time * 8.0 + index as f32 * 1.8).sin().abs())
                } else {
                    18.0 * 0.2
                };
                let bar = egui::Rect::from_center_size(
                    art.center() + egui::vec2(x, (18.0 - height) * 0.5),
                    egui::vec2(3.0, height),
                );
                ui.painter().rect_filled(bar, 2, p.primary);
            }
        }
        let end = row.right()
            - if queue {
                8.0 + if playing { 0.0 } else { 28.0 }
            } else {
                0.0
            };
        let labels = egui::Rect::from_min_max(
            egui::pos2(art.right() + 10.0, row.center().y - 16.0),
            egui::pos2(end, row.center().y + 16.0),
        );
        let play_hit = egui::Rect::from_min_max(
            egui::pos2(art.left(), row.top()),
            egui::pos2(end, row.bottom()),
        );
        let play = ui.interact(play_hit, ui.id().with("track"), egui::Sense::click());
        play.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &track.title)
        });
        if play.has_focus() {
            ui.painter().rect_stroke(
                play_hit,
                8,
                egui::Stroke::new(1.0_f32, p.primary),
                egui::StrokeKind::Inside,
            );
        }
        let mut text = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(labels)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        text.set_clip_rect(ui.clip_rect().intersect(labels));
        text.spacing_mut().item_spacing.y = 0.0;
        let title = if playing {
            RichText::new(&track.title)
                .font(egui::FontId::new(12.0, studio::bold_family()))
                .color(p.primary)
        } else {
            RichText::new(&track.title).size(12.0).color(p.text)
        };
        text.add(egui::Label::new(title).truncate());
        text.add(
            egui::Label::new(RichText::new(&track.artist).size(11.0).color(p.muted)).truncate(),
        );
        let mut handle = None;
        let mut remove = false;
        if queue && !playing {
            let drag = egui::Rect::from_center_size(
                egui::pos2(row.left() + 24.0, row.center().y),
                egui::Vec2::splat(32.0),
            );
            studio::material_icon(
                ui.painter(),
                drag.center(),
                "DragHandle",
                16.0,
                p.muted.gamma_multiply(0.5),
            );
            handle = Some(
                ui.interact(drag, ui.id().with("drag"), egui::Sense::drag())
                    .on_hover_cursor(egui::CursorIcon::Grab)
                    .on_hover_text("Reorder"),
            );
            let dismiss = egui::Rect::from_center_size(
                egui::pos2(end + 14.0, row.center().y),
                egui::Vec2::splat(28.0),
            );
            let button = ui.interact(dismiss, ui.id().with("remove"), egui::Sense::click());
            button.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Remove from queue")
            });
            let visibility = studio::motion(
                ui.ctx(),
                button.id.with("queue-remove-hover"),
                hovered || button.has_focus(),
                0.15,
            );
            if visibility > 0.0 {
                studio::material_icon(
                    ui.painter(),
                    dismiss.center(),
                    "Close",
                    14.0,
                    p.muted.gamma_multiply(visibility),
                );
            }
            remove = button.on_hover_text("Remove from queue").clicked();
        }
        (
            play.on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked(),
            remove,
            handle,
        )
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
        let buffering = self.playback_status == "Loading audio…";
        if playing || buffering {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        let seek = ui
            .allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 33.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.add_sized(
                        egui::vec2(58.0, 24.0),
                        egui::Label::new(
                            RichText::new(format_time(position))
                                .size(12.0)
                                .color(p.muted),
                        ),
                    );
                    let width = (ui.available_width() - 65.0).max(1.0);
                    let changed = studio::transport_slider(
                        ui,
                        "Playback position",
                        &mut position,
                        duration,
                        width,
                        true,
                    );
                    ui.add_sized(
                        egui::vec2(58.0, 24.0),
                        egui::Label::new(
                            RichText::new(format_time(duration))
                                .size(12.0)
                                .color(p.muted),
                        ),
                    );
                    changed
                },
            )
            .inner;
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 72.0), egui::Sense::hover());
        let middle = rect.center().x;
        // The Compose player distributes the row as 1 : 1.3 : 1.
        // Keep room for the controls when the independent floating window is narrow.
        let compact = self.preferences.desktop.compact_transport || rect.width() < 680.0;
        let control_size = if compact { 32.0 } else { 40.0 };
        let button_gap = if compact { 4.0 } else { 8.0 };
        let labeled = !compact && rect.width() >= 960.0;
        let play_width = if labeled { 128.0 } else { 46.0 };
        let buttons_width = control_size * 4.0 + play_width + button_gap * 4.0;
        let center_width = (rect.width() * (1.3 / 3.3)).max(buttons_width);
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
        let (cover, response) =
            info.allocate_exact_size(egui::Vec2::splat(52.0), egui::Sense::click());
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Expand player")
            .clicked()
        {
            self.expand_player();
        }
        if let Some(texture) = self.album_art.texture_for(art) {
            studio::rounded_artwork(&info, cover, texture, 7);
        } else {
            info.painter().rect_filled(cover, 7, p.selected);
            if buffering && self.preferences.desktop.animations {
                let spinner = egui::Rect::from_center_size(cover.center(), egui::Vec2::splat(20.0));
                egui::Spinner::new()
                    .color(p.on_selected)
                    .paint_at(&info, spinner);
            } else {
                studio::material_icon(
                    info.painter(),
                    cover.center(),
                    "MusicNote",
                    24.0,
                    p.on_selected,
                );
            }
        }
        let title = self.current.as_deref().unwrap_or("Not playing");
        let detail = if self.playback_status.is_empty() {
            current.as_ref().map_or("", |track| track.artist.as_str())
        } else {
            &self.playback_status
        };
        info.add_space(14.0 - info.spacing().item_spacing.x);
        // Anchor the like button against the end of the weighted column;
        // a short title must not pull it away from its Compose position.
        let like_rect = egui::Rect::from_center_size(
            egui::pos2(left.right() - 19.0, left.center().y),
            egui::Vec2::splat(36.0),
        );
        let like_visible = current.is_some() && like_rect.left() >= info.next_widget_position().x;
        let text_right = if like_visible {
            like_rect.left() - 10.0
        } else {
            left.right()
        };
        let text_width = (text_right - info.next_widget_position().x).max(0.0);
        if text_width > 0.0 {
            info.allocate_ui_with_layout(
                egui::vec2(text_width, 36.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.set_max_width(text_width);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(egui::Label::new(RichText::new(title).size(14.0).strong()).truncate());
                    ui.add(
                        egui::Label::new(RichText::new(detail).size(12.0).color(p.muted))
                            .truncate(),
                    )
                    .on_hover_text(detail);
                },
            );
        }
        if like_visible && let Some(track) = current.clone() {
            let mut like = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(like_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            let liked = self
                .preferences
                .liked
                .iter()
                .any(|item| item.id == track.id);
            if studio::shared_like_button(
                &mut like,
                liked,
                if liked {
                    "Remove from Liked Songs"
                } else {
                    "Save to Liked Songs"
                },
            ) {
                self.toggle_liked(track);
            }
        }
        let buttons =
            egui::Rect::from_center_size(center.center(), egui::vec2(buttons_width, 46.0));
        let mut controls = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(buttons)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        controls.spacing_mut().item_spacing.x = button_gap;
        if studio::transport_mode_button(
            &mut controls,
            "shuffle",
            if self.search_playback {
                "Shuffle unavailable for Search playback"
            } else if self.preferences.shuffle {
                "Disable shuffle"
            } else {
                "Enable shuffle"
            },
            control_size,
            !self.search_playback,
            self.preferences.shuffle && !self.search_playback,
            false,
        ) {
            self.preferences.shuffle = !self.preferences.shuffle;
        }
        let previous = studio::shared_transport_icon(
            &mut controls,
            "previous",
            &self.previous_track_label(),
            control_size,
            self.active || !self.played.is_empty(),
            false,
            false,
        );
        let toggle = if labeled && self.current.is_some() {
            studio::labeled_play_button(&mut controls, p, playing)
        } else {
            studio::shared_play_button(
                &mut controls,
                p,
                46.0,
                playing,
                self.current.is_some(),
                true,
            )
        };
        let next = studio::shared_transport_icon(
            &mut controls,
            "next",
            &self.next_track_label(),
            control_size,
            self.can_play_next(),
            false,
            false,
        );
        let repeat_icon = if self.preferences.repeat == Repeat::One {
            "repeat-one"
        } else {
            "repeat"
        };
        if studio::transport_mode_button(
            &mut controls,
            repeat_icon,
            self.preferences.repeat.label(),
            control_size,
            true,
            self.preferences.repeat != Repeat::Off,
            false,
        ) {
            self.preferences.repeat = self.preferences.repeat.next();
        }
        let mut tools = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(right)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        tools.spacing_mut().item_spacing.x = 0.0;
        let tool_size = if compact { 30.0 } else { 36.0 };
        let now_playing_available =
            ui.ctx().screen_rect().width() >= 900.0 && self.current.is_some();
        let now_playing_open =
            now_playing_available && self.preferences.show_now_playing && !self.queue_open;
        if studio::shared_transport_icon(
            &mut tools,
            "info",
            if now_playing_open {
                "Hide song info"
            } else {
                "Song info"
            },
            tool_size,
            now_playing_available,
            now_playing_open,
            false,
        ) {
            self.preferences.show_now_playing =
                self.queue_open || !self.preferences.show_now_playing;
            self.queue_open = false;
        }
        if studio::shared_transport_icon(
            &mut tools,
            "queue",
            if self.queue_open {
                "Hide queue"
            } else {
                "Queue"
            },
            tool_size,
            true,
            self.queue_open,
            false,
        ) {
            self.toggle_queue_panel(ui.ctx());
        }
        if studio::shared_transport_icon(
            &mut tools,
            "lyrics",
            if self.lyrics_activity.is_some() {
                "Hide lyrics"
            } else {
                "Lyrics"
            },
            tool_size,
            self.current.is_some(),
            self.lyrics_activity.is_some(),
            false,
        ) {
            self.toggle_lyrics_panel(ui.ctx());
        }
        // Keep the Rust-only actions' original responsiveness even though
        // the column now uses the Kotlin proportions.
        let legacy_tool_width = (rect.width() - (rect.width() * 0.36).max(224.0)) / 2.0;
        if legacy_tool_width >= 232.0 {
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
            if studio::shared_transport_icon(
                &mut tools,
                glyph,
                label,
                tool_size,
                !downloaded && current.is_some() && self.download_job.is_none(),
                downloaded || downloading,
                false,
            ) && let Some(track) = current
            {
                self.track_action(TrackAction::Download(track));
            }
        }
        let was_muted = self.preferences.muted;
        let mut slider_volume = if was_muted {
            0.0
        } else {
            self.preferences.volume
        };
        let volume_label_width = 34.0;
        let volume_button_width = 32.0;
        let stop_button_width = 24.0;
        let show_stop = legacy_tool_width >= 310.0;
        let available_slider_width = tools.available_width()
            - volume_label_width
            - volume_button_width
            - if show_stop { stop_button_width } else { 0.0 };
        let mut volume_change = if available_slider_width >= 42.0 {
            let (label, _) = tools
                .allocate_exact_size(egui::vec2(volume_label_width, 24.0), egui::Sense::hover());
            let gap = 8.0_f32.min(available_slider_width - 42.0);
            tools.add_space(gap);
            let changed = studio::transport_slider(
                &mut tools,
                "Volume",
                &mut slider_volume,
                100.0,
                (available_slider_width - gap).min(90.0),
                false,
            );
            let readout = if changed {
                slider_volume
            } else {
                self.preferences.volume
            };
            tools.painter().text(
                label.center(),
                egui::Align2::CENTER_CENTER,
                format!("{readout:.0}%"),
                egui::FontId::proportional(12.0),
                p.muted,
            );
            changed
        } else {
            false
        };
        // Kotlin's slider displays the effective volume. Moving it while muted
        // sets an audible volume, but toggling mute alone preserves the old level.
        if volume_change {
            self.preferences.volume = slider_volume;
            self.preferences.muted = false;
        }
        let silent = self.preferences.muted || self.preferences.volume <= 0.1;
        let toggle_mute = studio::shared_transport_icon(
            &mut tools,
            if silent {
                "mute"
            } else if self.preferences.volume < 50.0 {
                "volume-soft"
            } else {
                "volume"
            },
            if silent { "Unmute" } else { "Mute" },
            volume_button_width,
            true,
            false,
            false,
        );
        if toggle_mute {
            if silent && self.preferences.volume <= 0.1 {
                self.preferences.volume = 100.0;
                volume_change = true;
            }
            self.preferences.muted = !silent;
        }
        let stop = show_stop
            && studio::transport_icon(
                &mut tools,
                "■",
                "Stop",
                stop_button_width,
                self.active,
                false,
                false,
            );
        if let Some(player) = &self.player {
            if volume_change
                && let Err(error) =
                    player.command(&["set", "volume", &self.preferences.volume.to_string()])
            {
                self.playback_status = error;
            }
            if was_muted != self.preferences.muted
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
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        #[cfg(debug_assertions)]
        if std::env::var_os("METROLIST_UI_QA").is_some() {
            return;
        }
        eframe::set_value(storage, "preferences", &self.preferences);
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.font_picker
            .poll(ctx, &mut self.preferences.desktop.font);
        self.update_desktop_options(ctx);
        self.update_backup(ctx);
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
        self.update_room(ctx);
        self.room_prompt(ctx);
        if !self.room.guest() {
            self.update_radio(ctx);
        }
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
        if wallpaper_settings.enabled
            || self.lyrics_activity.is_some()
            || self.preferences.desktop.subtitles
        {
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
                    self.lyrics_offset + self.preferences.desktop.offset_ms / 1000.0,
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
                    self.filtered_results = Some(result.map(|page| {
                        self.paging = catalog::Paging::new(page.continuation);
                        if let Some(category) = self.search_category {
                            self.filter_cache
                                .insert(category, (page.sections.clone(), self.paging.clone()));
                        }
                        page.sections
                    }));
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

        if let Some(request) = &self.page_request {
            match request.try_recv() {
                Ok(Ok(page)) => {
                    if self.page == Page::Home {
                        self.paging.append(&mut self.sections, page, true);
                    } else if let (Some(category), Some(Ok(sections))) =
                        (self.search_category, &mut self.filtered_results)
                    {
                        self.paging.append(sections, page, false);
                        self.filter_cache
                            .insert(category, (sections.clone(), self.paging.clone()));
                    }
                    self.page_request = None;
                }
                Ok(Err(error)) => {
                    self.page_error = Some(error);
                    self.page_request = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.page_error = Some("The catalog request ended unexpectedly.".into());
                    self.page_request = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(request) = &self.supplemental_songs {
            match request.try_recv() {
                Ok(result) => {
                    self.supplemental_songs = None;
                    if let Ok(page) = result {
                        let sections = page.sections;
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
                        Ok(CatalogContent::Home(tracks, sections, chips, continuation)) => {
                            self.paging = catalog::Paging::new(continuation);
                            self.results = Ok(tracks);
                            self.sections = sections;
                            // Keep the original chip strip while a mood feed is active.
                            if self.home_chip.is_none() || self.home_chips.is_empty() {
                                self.home_chips = chips;
                            }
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

        let viewport_width = ctx.screen_rect().width();
        if viewport_width < 1500.0 && self.lyrics_activity.is_some() {
            self.queue_open = false;
            self.preferences.show_now_playing = false;
        }
        self.keyboard(ctx);
        self.media_shortcuts();
        let lyrics_as_drawer = viewport_width >= 1050.0;
        let immersive = if !lyrics_as_drawer && let Some(last_activity) = &mut self.lyrics_activity
        {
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
        if self.current.is_none()
            || self.lyrics_activity.is_some()
            || self.queue_open
            || ctx.memory(|m| m.has_focus(egui::Id::new("global-search")))
        {
            self.expanded = false;
        }
        if self.expanded
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.expanded = false;
        }
        let expand = studio::motion(ctx, egui::Id::new("expand-player"), self.expanded, 0.24);
        // Compose uses a slower entry than exit for the shared window chrome.
        let chrome_duration = if immersive { 0.25 } else { 0.35 };
        let chrome = studio::motion(
            ctx,
            egui::Id::new("lyrics-chrome"),
            !immersive,
            chrome_duration,
        ) * (1.0 - expand);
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
        let transport_visible =
            !immersive && (self.current.is_some() || !self.playback_status.is_empty());
        let transport = studio::motion(
            ctx,
            egui::Id::new("transport-chrome"),
            transport_visible,
            if transport_visible { 0.35 } else { 0.25 },
        ) * (1.0 - expand);
        if transport > 0.0 && !self.stage_enabled(ctx) {
            egui::TopBottomPanel::bottom("playback")
                .exact_height(112.0 * transport)
                .frame(egui::Frame::new().fill(p.container.gamma_multiply(transport)))
                .show(ctx, |panel| {
                    let width = panel.max_rect().width();
                    let ui = &mut studio::motion_panel(
                        panel,
                        egui::vec2(width, 112.0),
                        egui::Align2::LEFT_BOTTOM,
                        egui::vec2(14.0, 0.0),
                        transport,
                    );
                    self.player_bar(ui);
                });
        }

        if chrome > 0.0 {
            self.sidebar(ctx, chrome);
        }
        let right_player = studio::motion(
            ctx,
            egui::Id::new("right-player-panel-motion"),
            (self.lyrics_activity.is_none()
                || lyrics_as_drawer && ctx.screen_rect().width() >= 1500.0)
                && (self.queue_open
                    || (self.preferences.show_now_playing
                        && ctx.screen_rect().width() >= 900.0
                        && self.current.is_some())),
            0.24,
        ) * chrome;
        if right_player > 0.0 {
            self.right_player_panel(ctx, right_player);
        }

        let lyrics_drawer = studio::motion(
            ctx,
            egui::Id::new("lyrics-drawer-motion"),
            lyrics_as_drawer && self.lyrics_activity.is_some(),
            0.28,
        ) * chrome;
        if lyrics_drawer > 0.0 && lyrics_as_drawer {
            let width = (ctx.screen_rect().width() * 0.30).clamp(280.0, 460.0);
            egui::SidePanel::right("lyrics-side-drawer")
                .exact_width(width * lyrics_drawer)
                .resizable(false)
                .frame(
                    egui::Frame::new()
                        .fill(p.background)
                        .corner_radius(16)
                        .outer_margin(egui::Margin::symmetric(4, 4)),
                )
                .show(ctx, |panel| {
                    let rect = panel.max_rect();
                    let ui = &mut studio::motion_panel(
                        panel,
                        egui::vec2(width, rect.height()),
                        egui::Align2::LEFT_TOP,
                        egui::Vec2::ZERO,
                        lyrics_drawer,
                    );
                    self.lyrics_page(ui, 1.0, true);
                });
        }

        #[cfg(target_os = "linux")]
        self.pin.update(
            self.preferences.floating_player,
            self.preferences.pin_miniplayer,
        );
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

        if self.preferences.desktop.subtitles && self.lyrics_activity.is_none() && self.active {
            self.subtitle_overlay(ctx);
        }
        if self.expanded {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(p.container))
                .show(ctx, |ui| {
                    ui.multiply_opacity(expand);
                    self.expanded_player(ui);
                });
            self.playlist_dialog(ctx);
            return;
        }
        let lyrics_open = self.lyrics_activity.is_some() && !lyrics_as_drawer;
        let lyrics_fade = studio::motion(ctx, egui::Id::new("lyrics-page"), lyrics_open, 0.20);
        if lyrics_open {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| {
                    ui.set_opacity(lyrics_fade);
                    self.lyrics_page(ui, chrome, false);
                });
            self.playlist_dialog(ctx);
            return;
        }
        let offline_page = offline_pages::OfflinePage::from_page(&self.page);
        let inset = if offline_page.is_some() || matches!(self.page, Page::LocalPlaylist(_)) {
            0
        } else {
            16
        };
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(p.background)
                    .corner_radius(16)
                    .outer_margin(egui::Margin::symmetric(6, 4))
                    .inner_margin(egui::Margin::same(inset)),
            )
            .show(ctx, |ui| {
                let mut lane;
                let ui = if matches!(
                    self.page,
                    Page::Library | Page::Search(_) | Page::History | Page::Statistics
                ) {
                    let full = ui.available_rect_before_wrap();
                    let width = full.width().min(1400.0);
                    let rect = egui::Rect::from_min_size(
                        egui::pos2(full.center().x - width * 0.5, full.top()),
                        egui::vec2(width, full.height()),
                    );
                    lane = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                    &mut lane
                } else {
                    ui
                };
                if lyrics_fade > 0.0 {
                    ui.set_opacity((1.0 - lyrics_fade).max(0.28));
                }
                if self.preferences.desktop.animations {
                    let fraction = self.page_started.elapsed().as_secs_f32() / 0.2;
                    if fraction < 1. {
                        let progress = theme::fast_out_slow_in(fraction);
                        ui.multiply_opacity(progress);
                        ui.add_space((1. - progress) * 10.);
                        ctx.request_repaint();
                    }
                }
                if let Some(page) = offline_page {
                    self.offline_page(ui, page);
                    return;
                }
                if let Page::Playlist { id, title } = &self.page {
                    let (id, title) = (id.clone(), title.clone());
                    self.online_playlist_page(ui, &id, &title);
                    return;
                }
                let title = match &self.page {
                    Page::Home
                    | Page::Library
                    | Page::Together
                    | Page::Liked
                    | Page::Downloads
                    | Page::Cached => String::new(),
                    Page::History => "History".into(),
                    Page::Statistics => "Statistics".into(),
                    Page::Local => "Local music".into(),
                    Page::LocalPlaylist(_) => "Playlist".into(),
                    Page::Settings => String::new(),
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
                    // Shared Kotlin HomeContent caps the desktop content at 1400dp.
                    let full = ui.available_rect_before_wrap();
                    let width = full.width().min(1400.0);
                    let lane = egui::Rect::from_center_size(
                        full.center(),
                        egui::vec2(width, full.height()),
                    );
                    ui.scope_builder(egui::UiBuilder::new().max_rect(lane), |ui| {
                        ui.set_min_width(width);
                        egui::ScrollArea::vertical()
                            .id_salt("home-content")
                            .show(ui, |ui| {
                                self.home_category_chips(ui);
                                if self.preferences.desktop.hero {
                                    self.home_intro(ui);
                                } else if self.home_chip.is_none() {
                                    self.speed_dial(ui);
                                }
                                if self.pending.is_some() {
                                    ui.add_space(24.0);
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 12.0;
                                        ui.add(egui::Spinner::new().size(18.0));
                                        ui.label(RichText::new("Loading your mix…").color(p.muted));
                                    });
                                } else if let Err(error) = &self.results {
                                    ui.add_space(24.0);
                                    studio::heading(ui, "Your mix couldn’t load", 16.0);
                                    ui.label(
                                        RichText::new(
                                            "Search and offline music are still available.",
                                        )
                                        .color(p.muted),
                                    )
                                    .on_hover_text(error);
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
                                    self.more_metadata_button(ui);
                                }
                            });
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
                if matches!(self.page, Page::Local) {
                    self.local_music(ui);
                    self.local_input(ui);
                    return;
                }
                if self.page == Page::Together {
                    self.together_page(ui);
                    return;
                }
                if matches!(self.page, Page::Settings) {
                    self.settings_page(ui);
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
                    Page::Library => {
                        let Some(items) = self.collection_page(ui) else {
                            return;
                        };
                        downloaded = items;
                        downloaded.as_slice()
                    }
                    Page::History | Page::Statistics => {
                        downloaded = self.listening_summary(ui);
                        downloaded.as_slice()
                    }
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
                        Page::History | Page::Statistics => "No listening history for this period.",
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
                                                RichText::new(
                                                    if catalog::parse_duration(&track.artist)
                                                        .is_some()
                                                    {
                                                        "Unknown artist"
                                                    } else {
                                                        &track.artist
                                                    },
                                                )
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
                                    self.room.guest(),
                                ) {
                                    action = Some(Action::TrackControl(choice));
                                }
                            }
                        }
                    });
                match action {
                    Some(Action::TrackControl(action)) => self.track_action(action),
                    Some(Action::Play(index)) => {
                        if matches!(self.page, Page::Library | Page::Playlist { .. }) {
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

impl Desktop {
    fn settings_page(&mut self, ui: &mut egui::Ui) {
        const GROUPS: &[(&str, &str)] = &[
            ("Account", "AccountCircle"),
            ("Playback", "PlayArrow"),
            ("Appearance", "SettingsOutlined"),
            ("Lyrics", "Lyrics"),
            ("Desktop widgets", "Fullscreen"),
            ("Storage", "Download"),
            ("Backup & restore", "Refresh"),
            ("Listen Together", "Together"),
            ("Content", "MusicNote"),
        ];
        let panel = ui.available_rect_before_wrap();
        let width = panel.width().min(1240.0);
        let lane = egui::Rect::from_center_size(panel.center(), egui::vec2(width, panel.height()));
        ui.scope_builder(egui::UiBuilder::new().max_rect(lane), |ui| {
            ui.set_min_width(width);
            ui.set_max_width(width);
            let p = theme::palette(ui.ctx());
            studio::heading(ui, "Settings", 28.0);
            ui.add_space(12.0);
            let field_width = width.min(540.0);
            egui::Frame::new()
                .fill(p.high)
                .corner_radius(24)
                .inner_margin(egui::Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    ui.set_max_width(field_width);
                    ui.horizontal(|ui| {
                        let (icon, _) =
                            ui.allocate_exact_size(egui::Vec2::splat(24.0), egui::Sense::hover());
                        studio::material_icon(ui.painter(), icon.center(), "Search", 22.0, p.muted);
                        ui.add(
                            egui::TextEdit::singleline(&mut self.settings_query)
                                .id(egui::Id::new("settings-search"))
                                .frame(false)
                                .desired_width((field_width - 80.0).max(80.0))
                                .hint_text("Search settings"),
                        );
                        if !self.settings_query.is_empty()
                            && studio::header_button(ui, "×", "Clear settings search", true, false)
                        {
                            self.settings_query.clear();
                        }
                    });
                });
            ui.add_space(16.0);
            if width >= 900.0 {
                let rect = ui.available_rect_before_wrap();
                let left = egui::Rect::from_min_size(rect.min, egui::vec2(224.0, rect.height()));
                let right =
                    egui::Rect::from_min_max(egui::pos2(left.right() + 18.0, rect.top()), rect.max);
                let mut navigation = ui.new_child(egui::UiBuilder::new().max_rect(left));
                egui::Frame::new()
                    .fill(p.container)
                    .corner_radius(28)
                    .inner_margin(egui::Margin::same(8))
                    .show(&mut navigation, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("settings-category-nav")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for (index, (label, icon)) in GROUPS.iter().enumerate() {
                                    let selected = self.settings_category == index
                                        && self.settings_query.is_empty();
                                    let (rect, response) = ui.allocate_exact_size(
                                        egui::vec2(ui.available_width(), 48.0),
                                        egui::Sense::click(),
                                    );
                                    response.widget_info(|| {
                                        egui::WidgetInfo::selected(
                                            egui::WidgetType::Button,
                                            true,
                                            selected,
                                            *label,
                                        )
                                    });
                                    let hover = studio::motion(
                                        ui.ctx(),
                                        response.id.with("hover"),
                                        response.hovered() || response.has_focus(),
                                        0.16,
                                    );
                                    ui.painter().rect_filled(
                                        rect,
                                        24,
                                        if selected {
                                            p.selected
                                        } else {
                                            p.high.gamma_multiply(hover * 0.45)
                                        },
                                    );
                                    let tint = if selected { p.on_selected } else { p.muted };
                                    studio::material_icon(
                                        ui.painter(),
                                        rect.left_center() + egui::vec2(24.0, 0.0),
                                        icon,
                                        24.0,
                                        tint,
                                    );
                                    ui.painter().text(
                                        rect.left_center() + egui::vec2(48.0, 0.0),
                                        egui::Align2::LEFT_CENTER,
                                        *label,
                                        egui::FontId::proportional(14.0),
                                        if selected { p.on_selected } else { p.text },
                                    );
                                    if response.clicked() {
                                        self.settings_category = index;
                                        self.settings_query.clear();
                                    }
                                }
                            });
                    });
                let mut detail = ui.new_child(egui::UiBuilder::new().max_rect(right));
                self.settings_contents(&mut detail);
            } else {
                egui::ScrollArea::horizontal()
                    .id_salt("settings-category-compact")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (index, (label, _)) in GROUPS.iter().enumerate() {
                                if studio::expressive_chip(
                                    ui,
                                    label,
                                    self.settings_category == index
                                        && self.settings_query.is_empty(),
                                ) {
                                    self.settings_category = index;
                                    self.settings_query.clear();
                                }
                            }
                        });
                    });
                ui.add_space(12.0);
                self.settings_contents(ui);
            }
        });
    }

    fn settings_contents(&mut self, ui: &mut egui::Ui) {
        let query = self.settings_query.trim().to_lowercase();
        let category = self.settings_category;
        let matches_section = |group: usize, keywords: &str| {
            if query.is_empty() {
                category == group
            } else {
                query.split_whitespace().all(|word| keywords.contains(word))
            }
        };
        const ACCOUNT: &str = "account google login sign in out youtube";
        const PLAYBACK: &str =
            "playback autoplay speed seek duration volume sleep timer keyboard shortcuts history";
        const WIDGETS: &str = "desktop playback widgets pin miniplayer hyprland cava wallpaper lyrics visualizer floating player opacity spacing width height bars wave fullscreen";
        const DISPLAY: &str = "appearance display theme light dark system animation interface scale layout canvas stage matugen featured home compact player controls";
        const FONT: &str = "appearance display app font import ttf otf system";
        const APPEARANCE: &str =
            "appearance theme color accent dynamic album art black palette scheme";
        const LYRICS: &str = "lyrics subtitles text size spacing offset alignment word sync click seek auto scroll neutral color";
        const STORAGE: &str = "audio storage cache size limit volume";
        let mut found = false;
        let mut scroll = egui::ScrollArea::vertical().id_salt("studio-settings");
        let changed = ui.data_mut(|data| {
            let key = egui::Id::new("last-settings-query");
            let signature = format!("{category}:{query}");
            let changed = data.get_temp::<String>(key).as_ref() != Some(&signature);
            if changed {
                data.insert_temp(key, signature);
            }
            changed
        });
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show(ui, |ui| {
            if matches_section(0, ACCOUNT) {
                found = true;
                self.account_settings(ui);
            }
            if matches_section(1, PLAYBACK) {
                found = true;
                self.playback_section(ui);
            }
            if matches_section(4, WIDGETS) {
                found = true;
                self.widget_settings(ui);
            }
            if matches_section(2, DISPLAY) {
                found = true;
                self.display_settings(ui);
            }
            if matches_section(2, FONT) {
                found = true;
                self.font_settings(ui);
            }
            if matches_section(2, APPEARANCE) {
                found = true;
                self.appearance_section(ui);
            }
            if matches_section(3, LYRICS) {
                found = true;
                self.lyrics_section(ui);
            }
            if matches_section(6, "backup restore library automatic daily weekly monthly") {
                found = true;
                self.backup_settings(ui);
            }
            if matches_section(
                7,
                "listen together room server username host suggestions auto approve",
            ) {
                found = true;
                self.room_settings(ui);
            }
            if matches_section(5, STORAGE) {
                found = true;
                self.storage_settings(ui);
            }
            if matches_section(
                8,
                "content hide explicit video music songs youtube shorts filter catalog",
            ) {
                found = true;
                self.content_settings(ui);
            }
            if !found {
                ui.label("No matching settings");
            }
        });
    }
    fn account_settings(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let p = theme::palette(&ctx);
        let name = self.account.as_ref().map(|account| account.name.clone());
        let signed_in = name.is_some();
        let awaiting = self.login.is_some();
        let error = self.login_error.clone();
        let mut sign_in = false;
        let mut sign_out = false;
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space((8.0 - ui.spacing().item_spacing.x).max(0.0));
            studio::eyebrow(ui, "ACCOUNT");
        });
        ui.add_space(8.0);
        studio::settings_card(ui, 0, 1, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let (badge, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(40.0), egui::Sense::hover());
                let accent = p.primary;
                let center = badge.center();
                ui.painter().rect_filled(
                    badge,
                    12,
                    accent.gamma_multiply(if signed_in { 0.18 } else { 0.10 }),
                );
                if !signed_in {
                    ui.painter()
                        .circle_stroke(center, 10.0, egui::Stroke::new(1.5_f32, accent));
                }
                ui.painter()
                    .circle_filled(center - egui::vec2(0.0, 3.5), 3.0, accent);
                let body = egui::Rect::from_min_max(
                    center + egui::vec2(-6.0, 1.0),
                    center + egui::vec2(6.0, 7.0),
                );
                ui.painter().rect_filled(body, 4, accent);
                let trailing = if signed_in { 104.0 } else { 0.0 };
                let width = (ui.available_width() - trailing).max(1.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(width, 40.0),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(
                            egui::Label::new(
                                RichText::new(name.as_deref().unwrap_or("Not signed in"))
                                    .size(16.0),
                            )
                            .truncate(),
                        );
                        let detail = if signed_in {
                            "YouTube playlists · Connected for this session"
                        } else {
                            "Sign in to access your library and playlists"
                        };
                        ui.add(
                            egui::Label::new(RichText::new(detail).size(14.0).color(p.muted))
                                .truncate(),
                        )
                        .on_hover_text(detail);
                    },
                );
                if signed_in {
                    sign_out = ui
                        .add(
                            egui::Button::new(RichText::new("Sign out").color(p.primary))
                                .min_size(egui::vec2(88.0, 40.0))
                                .fill(egui::Color32::TRANSPARENT)
                                .stroke(egui::Stroke::new(1.0_f32, p.outline))
                                .corner_radius(20),
                        )
                        .clicked();
                }
            });

            if !signed_in {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let indent = 56.0_f32.min((ui.available_width() - 182.0).max(0.0));
                    ui.add_space(indent);
                    let label = if awaiting {
                        "Waiting for Google…"
                    } else {
                        "Sign in with Google"
                    };
                    let action = ui.add_enabled(
                        !awaiting,
                        egui::Button::new(
                            RichText::new(format!("      {label}")).color(p.on_primary),
                        )
                        .fill(p.primary)
                        .min_size(egui::vec2(176.0, 40.0))
                        .corner_radius(20),
                    );
                    if awaiting {
                        let spinner = egui::Rect::from_center_size(
                            action.rect.left_center() + egui::vec2(19.0, 0.0),
                            egui::Vec2::splat(14.0),
                        );
                        ui.put(spinner, egui::Spinner::new().size(14.0).color(p.on_primary));
                    } else {
                        studio::icon(
                            ui.painter(),
                            action.rect.left_center() + egui::vec2(19.0, 0.0),
                            "→",
                            p.on_primary,
                        );
                    }
                    sign_in = action.clicked();
                });
            }
            if let Some(error) = error.as_deref() {
                ui.label(RichText::new(error).size(12.0).color(p.tertiary));
            }
        });
        if sign_out {
            self.account = None;
            self.history
                .retain(|page| !matches!(page, Page::Playlist { .. }));
            self.forward
                .retain(|page| !matches!(page, Page::Playlist { .. }));
        } else if sign_in {
            self.sign_in(&ctx);
        }
        ui.add_space(16.0);
    }
    fn content_settings(&mut self, ui: &mut egui::Ui) {
        studio::eyebrow(ui, "CONTENT");
        let filters = &mut self.preferences.content_filters;
        for (index, (label, detail, enabled)) in [
            (
                "Hide explicit content",
                "Hide songs and albums marked explicit",
                &mut filters.hide_explicit,
            ),
            (
                "Hide video songs",
                "Hide songs tagged as videos rather than audio tracks",
                &mut filters.hide_video_songs,
            ),
            (
                "Hide YouTube Shorts",
                "Hide Shorts playlists",
                &mut filters.hide_youtube_shorts,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            studio::settings_card(ui, index, 3, |ui| {
                studio::settings_row(ui, "♫", label, detail, |ui| {
                    studio::switch(ui, label, enabled);
                });
            });
        }
        ui.add_space(8.0);
        ui.label("Applies to catalog feeds and online playlist results. Items without metadata may remain visible.");
    }
    fn playback_section(&mut self, ui: &mut egui::Ui) {
        studio::eyebrow(ui, "PLAYBACK");
        studio::settings_card(ui, 0, 1, |ui| {
            studio::settings_row(
                ui,
                "♫",
                "Autoplay",
                "Play similar songs when the queue ends",
                |ui| {
                    studio::switch(ui, "Autoplay", &mut self.preferences.autoplay);
                },
            );
        });
        ui.add_space(16.0);
        self.playback_settings(ui);
    }
    fn widget_settings(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        studio::eyebrow(ui, "DESKTOP PLAYBACK WIDGETS");
        studio::settings_card(ui, 0, 1, |ui| {
            studio::settings_row(ui, "mini-player", "Floating music player", "", |ui| {
                studio::switch(
                    ui,
                    "Floating music player",
                    &mut self.preferences.floating_player,
                )
            });
        });
        let lyrics_settings = &mut self.preferences.wallpaper_lyrics;
        #[cfg(target_os = "linux")]
        if hyprland::socket().is_some() {
            studio::settings_card(ui, 0, 1, |ui| {
                studio::settings_row(
                    ui,
                    "mini-player",
                    "Pin miniplayer on Hyprland",
                    "Keep the miniplayer visible across workspaces when it opens",
                    |ui| {
                        studio::switch(
                            ui,
                            "Pin miniplayer on Hyprland",
                            &mut self.preferences.pin_miniplayer,
                        )
                    },
                );
            });
        }
        studio::settings_card(ui, 0, 1, |ui| {
            studio::settings_row(
                ui,
                "lyrics",
                "Wallpaper lyrics",
                "Synced to Metrolist playback",
                |ui| {
                    studio::switch(ui, "Wallpaper lyrics", &mut lyrics_settings.enabled);
                },
            );
            if let Some(status) = &self.wallpaper_lyrics.status {
                ui.label(RichText::new(status).color(p.muted));
            }
            #[cfg(target_os = "linux")]
            {
                if ui.button("Import End-4 lyrics settings").clicked() {
                    self.wallpaper_lyrics_import = Some(
                        lyrics_settings
                            .import_end4()
                            .err()
                            .unwrap_or_else(|| "End-4 lyrics settings imported.".into()),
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
                    studio::switch(ui, "CAVA wallpaper visualizer", &mut settings.enabled);
                },
            );
            if let Some(status) = &self.visualizer.status {
                ui.label(RichText::new(status).color(p.muted));
            }
            #[cfg(target_os = "linux")]
            {
                if ui.button("Import End-4 visualizer settings").clicked() {
                    self.visualizer_import = Some(
                        settings
                            .import_end4()
                            .err()
                            .unwrap_or_else(|| "End-4 visualizer settings imported.".into()),
                    );
                }
                if let Some(status) = &self.visualizer_import {
                    ui.label(RichText::new(status).color(p.muted));
                }
            }
        });
        studio::settings_card(ui, 1, 8, |ui| {
            studio::settings_row(ui, "spectrum", "Draw visualizer as a wave", "", |ui| {
                studio::switch(ui, "Draw visualizer as a wave", &mut settings.wave);
            });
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
                if studio::settings_slider(ui, label, &mut amount, min, max, unit) {
                    *value = amount as u16;
                }
            });
        }
        settings.opacity = opacity as u8;
        ui.add_space(16.0);
    }
    fn appearance_section(&mut self, ui: &mut egui::Ui) {
        self.appearance(ui);
        ui.add_space(14.0);
    }
    fn lyrics_section(&mut self, ui: &mut egui::Ui) {
        self.lyric_settings(ui);
    }
    fn storage_settings(&mut self, ui: &mut egui::Ui) {
        studio::eyebrow(ui, "AUDIO CACHE");
        let previous_limit = self.preferences.cache_limit_mib;
        studio::settings_card(ui, 0, 1, |ui| {
            let summary = if previous_limit == 0 {
                "Caching disabled".to_owned()
            } else {
                format!("{} songs cached by Metrolist Rust", self.native_cache.len())
            };
            studio::settings_row(ui, "storage", "Cache size limit", &summary, |_| {});
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                for limit in cache::LIMITS_MIB {
                    let label = if limit == 0 {
                        "Disabled".into()
                    } else {
                        format!("{limit} MB")
                    };
                    if studio::settings_chip(ui, &label, previous_limit == limit) {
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
                studio::settings_slider(ui, "Volume", &mut self.preferences.volume, 0.0, 100.0, "%")
            })
            .inner
            && let Some(player) = &self.player
            && let Err(error) =
                player.command(&["set", "volume", &self.preferences.volume.to_string()])
        {
            self.playback_status = error;
        }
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
    guest: bool,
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
        if guest && ui.button("Suggest to host").clicked() {
            action = Some(TrackAction::Suggest(track.clone()));
            ui.close();
        }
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
            Self::Together => ("together", ""),
            Self::Library => ("library", ""),
            Self::Search(query) => ("search", query),
            Self::Liked => ("liked", ""),
            Self::History => ("history", ""),
            Self::Statistics => ("statistics", ""),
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
