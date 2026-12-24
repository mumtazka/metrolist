use serde_json::{Value, json};
use std::{collections::HashSet, time::Duration};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Track {
    #[serde(default)]
    pub content: ContentMetadata,
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default, alias = "albumArt")]
    pub artwork: Option<String>,
    #[serde(default, alias = "durationMs")]
    pub duration_ms: Option<u64>,
}

/// Metadata supplied by the catalog; missing data is not a clean-content guarantee.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ContentMetadata {
    pub explicit: Option<bool>,
    pub music_video_type: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ContentFilters {
    pub hide_explicit: bool,
    pub hide_video_songs: bool,
    pub hide_youtube_shorts: bool,
}

impl ContentFilters {
    pub fn allows_track(self, track: &Track) -> bool {
        !(self.hide_explicit && track.content.explicit == Some(true)
            || self.hide_video_songs
                && track
                    .content
                    .music_video_type
                    .as_deref()
                    .is_some_and(|kind| kind != "MUSIC_VIDEO_TYPE_ATV"))
    }
    pub fn allows(self, item: &Item) -> bool {
        match item {
            Item::Song(track) => self.allows_track(track),
            Item::Browse {
                category,
                id,
                explicit,
                ..
            } => {
                !(self.hide_explicit && *category == Category::Album && *explicit == Some(true)
                    || self.hide_youtube_shorts
                        && *category == Category::Playlist
                        && id.strip_prefix("VL").unwrap_or(id).starts_with("SS"))
            }
        }
    }
}

fn explicit_badge(renderer: &Value) -> Option<bool> {
    renderer
        .get("badges")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|badge| {
            badge
                .pointer("/musicInlineBadgeRenderer/icon/iconType")
                .and_then(Value::as_str)
                == Some("MUSIC_EXPLICIT_BADGE")
        })
        .then_some(true)
}

fn content_metadata(renderer: &Value) -> ContentMetadata {
    let music_video_type = [
        "/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint",
        "/thumbnailOverlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint",
        "/navigationEndpoint",
        "/onTap",
        "/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/navigationEndpoint",
    ].into_iter().filter_map(|path| renderer.pointer(path))
        .find_map(|endpoint| ["watchEndpoint", "watchPlaylistEndpoint"].into_iter().find_map(|key|
            endpoint.get(key)?.pointer("/watchEndpointMusicSupportedConfigs/watchEndpointMusicConfig/musicVideoType")
                .and_then(Value::as_str).filter(|kind| !kind.is_empty() && kind.len() <= 128)
        )).map(str::to_owned);
    ContentMetadata {
        explicit: explicit_badge(renderer),
        music_video_type,
    }
}

impl Track {
    pub fn cover_url(&self) -> Option<std::borrow::Cow<'_, str>> {
        self.artwork
            .as_deref()
            .filter(|url| valid_artwork_url(url))
            .map(std::borrow::Cow::Borrowed)
            .or_else(|| {
                valid_id(&self.id)
                    .then(|| format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", self.id).into())
            })
    }
}

pub fn client() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(3))
        .timeout(Duration::from_secs(8))
        .build()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomeChip {
    pub label: String,
    pub browse_id: String,
    pub params: String,
}
fn home_chips(body: &Value) -> Vec<HomeChip> {
    fn collect(value: &Value, output: &mut Vec<HomeChip>) {
        if output.len() >= 24 {
            return;
        }
        if let Some(chip) = value.get("chipCloudChipRenderer") {
            let endpoint = chip
                .pointer("/navigationEndpoint/browseEndpoint")
                .or_else(|| chip.pointer("/onTap/browseEndpoint"));
            let label = chip
                .pointer("/text/runs/0/text")
                .or_else(|| chip.pointer("/text/simpleText"))
                .and_then(Value::as_str);
            if let (Some(endpoint), Some(label)) = (endpoint, label) {
                if let (Some(id), Some(params)) =
                    (endpoint["browseId"].as_str(), endpoint["params"].as_str())
                {
                    if valid_browse_id(id)
                        && !label.is_empty()
                        && label.len() <= 100
                        && !params.is_empty()
                        && params.len() <= 4096
                        && !output.iter().any(|existing| existing.label == label)
                    {
                        output.push(HomeChip {
                            label: label.into(),
                            browse_id: id.into(),
                            params: params.into(),
                        });
                    }
                }
            }
            return;
        }
        match value {
            Value::Array(values) => values.iter().for_each(|value| collect(value, output)),
            Value::Object(values) => values.values().for_each(|value| collect(value, output)),
            _ => {}
        }
    }
    let mut output = Vec::new();
    collect(body, &mut output);
    output
}

pub fn home(
    agent: &ureq::Agent,
    chip: Option<&HomeChip>,
) -> Result<
    (
        Vec<Track>,
        Vec<Section>,
        Vec<HomeChip>,
        Option<Continuation>,
    ),
    String,
> {
    let query = match chip {
        Some(chip) => json!({"browseId":chip.browse_id,"params":chip.params}),
        None => json!({"browseId":"FEmusic_home"}),
    };
    load(agent, "browse", query).map(|body| {
        let cursor = body.pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer").and_then(cursor);
        (tracks(&body), sections(&body), home_chips(&body), context_cursor(&body, cursor))
    })
}

#[test]
fn home_chips_use_real_browse_endpoints_and_deduplicate() {
    let chip = json!({"chipCloudChipRenderer":{"text":{"runs":[{"text":"Focus"}]},"navigationEndpoint":{"browseEndpoint":{"browseId":"FEmusic_home","params":"abc"}}}});
    let invalid = json!({"chipCloudChipRenderer":{"text":{"simpleText":"Bad"},"navigationEndpoint":{"browseEndpoint":{"browseId":"../x","params":"abc"}}}});
    let result = home_chips(&json!([chip.clone(), chip, invalid]));
    assert_eq!(
        result,
        vec![HomeChip {
            label: "Focus".into(),
            browse_id: "FEmusic_home".into(),
            params: "abc".into()
        }]
    );
}

pub fn search(agent: &ureq::Agent, query: &str) -> Result<Vec<Section>, String> {
    load(agent, "search", json!({"query": query})).map(|body| sections(&body))
}

pub fn search_category(
    agent: &ureq::Agent,
    query: &str,
    category: Category,
) -> Result<CatalogPage, String> {
    let params = match category {
        Category::Song => "EgWKAQIIAWoKEAkQBRAKEAMQBA%3D%3D",
        Category::Album => "EgWKAQIYAWoKEAkQChAFEAMQBA%3D%3D",
        Category::Artist => "EgWKAQIgAWoKEAkQChAFEAMQBA%3D%3D",
        Category::Playlist => "EgeKAQQoAEABagoQAxAEEAoQCRAF",
    };
    load(agent, "search", json!({"query": query, "params": params}))
        .map(|body| filtered_page(&body))
}
fn filtered_page(body: &Value) -> CatalogPage {
    let entries = body.pointer("/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .and_then(Value::as_array);
    let continuation = entries
        .into_iter()
        .flatten()
        .find_map(|section| section.get("musicShelfRenderer").and_then(cursor));
    let mut sections = sections(body);
    let mut known: HashSet<_> = sections
        .iter()
        .flat_map(|s| &s.items)
        .map(|item| (item.category(), item.parts().0.to_owned()))
        .collect();
    let extra: Vec<_> = entries
        .into_iter()
        .flatten()
        .filter_map(|section| {
            section
                .pointer("/itemSectionRenderer/contents")
                .and_then(Value::as_array)
        })
        .flatten()
        .filter_map(parse_item)
        .filter(|item| known.insert((item.category(), item.parts().0.to_owned())))
        .collect();
    if !extra.is_empty() {
        sections.push(Section {
            title: "More results".into(),
            items: extra,
        });
    }
    CatalogPage {
        sections,
        continuation: context_cursor(body, continuation),
    }
}

pub fn radio(agent: &ureq::Agent, seed: &str) -> Result<Vec<Track>, String> {
    if !valid_id(seed) {
        return Err("Invalid radio seed.".into());
    }
    let body = load(
        agent,
        "next",
        json!({
            "videoId": seed,
            "playlistId": format!("RDAMVM{seed}"),
            "enablePersistentPlaylistPanel": true,
            "isAudioOnly": true,
            "tunerSettingValue": "AUTOMIX_SETTING_NORMAL",
        }),
    )?;
    let panel = radio_panel(&body).ok_or("YouTube Music did not return a radio queue.")?;
    let tracks = radio_tracks(panel, seed);
    if tracks.is_empty()
        && let Some(endpoint) = panel.iter().find_map(|entry| entry.pointer(
            "/automixPreviewVideoRenderer/content/automixPlaylistVideoRenderer/navigationEndpoint/watchPlaylistEndpoint",
        ))
        && let Some(playlist) = endpoint.get("playlistId").and_then(Value::as_str).filter(|id| valid_browse_id(id))
    {
        let mut request = json!({"playlistId": playlist, "isAudioOnly": true, "enablePersistentPlaylistPanel": true});
        if let Some(params) = endpoint.get("params").and_then(Value::as_str) {
            request["params"] = json!(params);
        }
        let body = load(agent, "next", request)?;
        return Ok(radio_panel(&body).map_or_else(Vec::new, |panel| radio_tracks(panel, seed)));
    }
    Ok(tracks)
}

fn radio_panel(body: &Value) -> Option<&Vec<Value>> {
    body.pointer("/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs")
        .and_then(Value::as_array)?
        .iter()
        .find_map(|tab| tab.pointer("/tabRenderer/content/musicQueueRenderer/content/playlistPanelRenderer/contents").and_then(Value::as_array))
}

fn radio_tracks(entries: &[Value], seed: &str) -> Vec<Track> {
    let mut seen = HashSet::from([seed]);
    entries
        .iter()
        .filter_map(|entry| {
            let item = entry.get("playlistPanelVideoRenderer").or_else(|| {
                entry.pointer(
                    "/playlistPanelVideoWrapperRenderer/primaryRenderer/playlistPanelVideoRenderer",
                )
            })?;
            let id = item.get("videoId").and_then(Value::as_str)?;
            let title = item
                .pointer("/title/runs/0/text")
                .or_else(|| item.pointer("/title/simpleText"))
                .and_then(Value::as_str)?;
            if !valid_id(id) || title.trim().is_empty() || !seen.insert(id) {
                return None;
            }
            let byline = item
                .pointer("/longBylineText/runs")
                .or_else(|| item.pointer("/shortBylineText/runs"));
            Some(Track {
                content: content_metadata(item),
                id: id.to_owned(),
                title: title.to_owned(),
                artist: artist_name(byline).to_owned(),
                album: album_from_runs(byline),
                artwork: item
                    .pointer("/thumbnail/thumbnails")
                    .and_then(Value::as_array)
                    .and_then(|images| images.last())
                    .and_then(|image| image["url"].as_str())
                    .map(str::to_owned),
                duration_ms: item
                    .pointer("/lengthText/runs/0/text")
                    .or_else(|| item.pointer("/lengthText/simpleText"))
                    .and_then(Value::as_str)
                    .and_then(parse_duration),
            })
        })
        .collect()
}

pub fn explore(agent: &ureq::Agent, id: &str) -> Result<Vec<Section>, String> {
    if !valid_browse_id(id) {
        return Err("Invalid YouTube browse ID.".into());
    }
    load(agent, "browse", json!({"browseId": id})).map(|body| {
        let mut results = sections(&body);
        if results.is_empty() {
            let items: Vec<_> = tracks(&body).into_iter().map(Item::Song).collect();
            if !items.is_empty() {
                results.push(Section {
                    title: "Songs".into(),
                    items,
                });
            }
        }
        results
    })
}

fn load(agent: &ureq::Agent, endpoint: &str, body: Value) -> Result<Value, String> {
    load_with_cursor(agent, endpoint, body, None)
}
fn load_with_cursor(
    agent: &ureq::Agent,
    endpoint: &str,
    mut body: Value,
    continuation: Option<&Continuation>,
) -> Result<Value, String> {
    let origin = "https://music.youtube.com";
    let version = "1.20261006.10.00";
    body["context"] = json!({"client":{
        "clientName":"WEB_REMIX", "clientVersion":version, "hl":"en", "gl":"US"
    }});
    if let Some(visitor) = continuation.and_then(|c| c.visitor.as_ref()) {
        body["context"]["client"]["visitorData"] = json!(visitor);
    }
    let url = format!("{origin}/youtubei/v1/{endpoint}");
    // Match the pinned Kotlin InnerTubeX metadata transport:
    // browse sends its cursor in BrowseBody, search uses both query parameters.
    if endpoint == "browse"
        && let Some(token) = continuation
    {
        body["continuation"] = json!(token.token);
    }
    let request = || {
        let mut request = agent.post(&url).query("prettyPrint", "false");
        if endpoint == "search"
            && let Some(token) = continuation
        {
            request = request
                .query("continuation", &token.token)
                .query("ctoken", &token.token);
        }
        request
            .set("X-Origin", origin)
            .set("Referer", "https://music.youtube.com/")
            .set(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0",
            )
            .set("X-YouTube-Client-Name", "67")
            .set("X-YouTube-Client-Version", version)
            .send_json(body.clone())
            .map_err(|error| match error {
                ureq::Error::Status(code, _) => Some(code),
                _ => None,
            })
    };

    let response = match request() {
        Err(Some(500 | 502 | 503 | 504)) => {
            std::thread::sleep(Duration::from_millis(250));
            request()
        }
        result => result,
    }
    .map_err(|error| match error {
        Some(code) => format!("YouTube returned HTTP {code}."),
        None => "Could not connect to YouTube Music.".into(),
    })?;
    let body: Value = response
        .into_json()
        .map_err(|_| "Invalid YouTube response.")?;
    if body.get("contents").is_none()
        && continuation.is_none_or(|_| {
            body.get("continuationContents").is_none()
                && body.get("onResponseReceivedActions").is_none()
        })
    {
        return Err("YouTube returned an unsupported response.".into());
    }
    Ok(body)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Song,
    Album,
    Artist,
    Playlist,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Self::Song => "Songs",
            Self::Album => "Albums",
            Self::Artist => "Artists",
            Self::Playlist => "Playlists",
        }
    }

    pub fn singular(self) -> &'static str {
        match self {
            Self::Song => "Song",
            Self::Album => "Album",
            Self::Artist => "Artist",
            Self::Playlist => "Playlist",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Song(Track),
    Browse {
        category: Category,
        explicit: Option<bool>,
        id: String,
        title: String,
        detail: String,
        artwork: Option<String>,
    },
}

impl Item {
    pub fn category(&self) -> Category {
        match self {
            Self::Song(_) => Category::Song,
            Self::Browse { category, .. } => *category,
        }
    }

    pub fn parts(&self) -> (&str, &str, &str, Option<&str>) {
        match self {
            Self::Song(track) => (
                &track.id,
                &track.title,
                &track.artist,
                track.artwork.as_deref(),
            ),
            Self::Browse {
                id,
                title,
                detail,
                artwork,
                ..
            } => (id, title, detail, artwork.as_deref()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Section {
    pub title: String,
    pub items: Vec<Item>,
}

/// The active metadata page and its server-provided cursor. Never infer tokens.
#[derive(Clone, Debug)]
pub struct CatalogPage {
    pub sections: Vec<Section>,
    pub continuation: Option<Continuation>,
}

/// Retain only anonymous, server-issued visitor context for this metadata feed.
/// Keeping it with the cursor prevents unrelated requests from replacing it.
#[derive(Clone, PartialEq, Eq)]
pub struct Continuation {
    token: String,
    visitor: Option<String>,
}
impl std::fmt::Debug for Continuation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Continuation")
            .field("has_visitor", &self.visitor.is_some())
            .finish_non_exhaustive()
    }
}
fn context_cursor(body: &Value, token: Option<String>) -> Option<Continuation> {
    let visitor = body
        .pointer("/responseContext/visitorData")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 4096)
        .map(str::to_owned);
    token.map(|token| Continuation { token, visitor })
}

fn valid_cursor(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 8192)
        .map(str::to_owned)
}
fn cursor(renderer: &Value) -> Option<String> {
    renderer.get("continuations").and_then(Value::as_array).into_iter().flatten()
        .find_map(|entry| entry.pointer("/nextContinuationData/continuation").and_then(valid_cursor))
        .or_else(|| renderer.get("contents").and_then(Value::as_array).into_iter().flatten()
            .find_map(|entry| entry.pointer("/continuationItemRenderer/continuationEndpoint/continuationCommand/token").and_then(valid_cursor)))
}
fn continuation_page(body: &Value, home: bool) -> CatalogPage {
    let key = if home {
        "sectionListContinuation"
    } else {
        "musicShelfContinuation"
    };
    let renderer = body.get("continuationContents").and_then(|v| v.get(key));
    let actions = body
        .get("onResponseReceivedActions")
        .and_then(Value::as_array);
    let entries = renderer
        .and_then(|v| v.get("contents"))
        .and_then(Value::as_array)
        .or_else(|| {
            actions?.iter().find_map(|action| {
                action
                    .pointer("/appendContinuationItemsAction/continuationItems")
                    .and_then(Value::as_array)
            })
        });
    let Some(entries) = entries else {
        return CatalogPage {
            sections: Vec::new(),
            continuation: None,
        };
    };
    let sections = if home {
        sections(&Value::Array(entries.clone()))
    } else {
        let items: Vec<_> = entries.iter().filter_map(parse_item).collect();
        if items.is_empty() {
            Vec::new()
        } else {
            vec![Section {
                title: "More results".into(),
                items,
            }]
        }
    };
    let continuation = if sections.is_empty() {
        None
    } else {
        renderer.and_then(cursor).or_else(|| {
            entries.iter().find_map(|entry| {
                entry
                    .pointer(
                        "/continuationItemRenderer/continuationEndpoint/continuationCommand/token",
                    )
                    .and_then(valid_cursor)
            })
        })
    };
    CatalogPage {
        sections,
        continuation: context_cursor(body, continuation),
    }
}
pub fn more_metadata(
    agent: &ureq::Agent,
    home: bool,
    token: &Continuation,
) -> Result<CatalogPage, String> {
    if token.token.is_empty() || token.token.len() > 8192 {
        return Err("Invalid catalog pagination token.".into());
    }
    load_with_cursor(
        agent,
        if home { "browse" } else { "search" },
        json!({}),
        Some(token),
    )
    .map(|body| {
        let mut page = continuation_page(&body, home);
        if let Some(next) = &mut page.continuation {
            if next.visitor.is_none() {
                next.visitor = token.visitor.clone();
            }
        }
        page
    })
}

/// Bound each feed, stop repeated cursors, and preserve the user's result order.
#[derive(Clone, Debug, Default)]
pub struct Paging {
    pub next: Option<Continuation>,
    seen: HashSet<String>,
}
impl Paging {
    pub fn new(next: Option<Continuation>) -> Self {
        Self {
            next,
            seen: HashSet::new(),
        }
    }
    pub fn append(&mut self, sections: &mut Vec<Section>, mut page: CatalogPage, home: bool) {
        if let Some(token) = self.next.take() {
            self.seen.insert(token.token);
        }
        let mut changed = false;
        if home {
            for mut section in page.sections.drain(..) {
                if let Some(existing) = sections.iter_mut().find(|s| s.title == section.title) {
                    let mut known: HashSet<_> = existing
                        .items
                        .iter()
                        .map(|item| (item.category(), item.parts().0.to_owned()))
                        .collect();
                    section
                        .items
                        .retain(|item| known.insert((item.category(), item.parts().0.to_owned())));
                    changed |= !section.items.is_empty();
                    existing.items.extend(section.items);
                } else if !section.items.is_empty() {
                    changed = true;
                    sections.push(section);
                }
            }
        } else {
            let mut known: HashSet<_> = sections
                .iter()
                .flat_map(|s| &s.items)
                .map(|item| (item.category(), item.parts().0.to_owned()))
                .collect();
            for mut section in page.sections.drain(..) {
                section
                    .items
                    .retain(|item| known.insert((item.category(), item.parts().0.to_owned())));
                if !section.items.is_empty() {
                    changed = true;
                    sections.push(section);
                }
            }
        }
        self.next = page
            .continuation
            .filter(|token| changed && self.seen.len() < 12 && !self.seen.contains(&token.token));
    }
}

fn valid_browse_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 150
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn sections(body: &Value) -> Vec<Section> {
    let mut output = Vec::new();
    collect_sections(body, &mut output);
    output
}

fn collect_sections(value: &Value, output: &mut Vec<Section>) {
    const SHELVES: [(&str, &str, &str); 4] = [
        (
            "musicCardShelfRenderer",
            "/header/musicCardShelfHeaderBasicRenderer/title/runs/0/text",
            "Top result",
        ),
        ("musicShelfRenderer", "/title/runs/0/text", "Songs"),
        ("musicPlaylistShelfRenderer", "/title/runs/0/text", "Songs"),
        (
            "musicCarouselShelfRenderer",
            "/header/musicCarouselShelfBasicHeaderRenderer/title/runs/0/text",
            "More",
        ),
    ];
    for (renderer, header, fallback) in SHELVES {
        if let Some(shelf) = value.get(renderer) {
            let title = shelf
                .pointer(header)
                .and_then(Value::as_str)
                .unwrap_or(fallback)
                .to_owned();
            let mut seen = HashSet::new();
            let mut items = Vec::new();
            let entries = std::iter::once(value)
                .filter(|_| renderer == "musicCardShelfRenderer")
                .chain(shelf["contents"].as_array().into_iter().flatten());
            for entry in entries {
                if let Some(item) = parse_item(entry) {
                    let (id, ..) = item.parts();
                    if seen.insert((item.category(), id.to_owned())) {
                        items.push(item);
                    }
                }
            }
            if !items.is_empty() {
                output.push(Section { title, items });
            }
            return;
        }
    }
    match value {
        Value::Array(items) => items
            .iter()
            .for_each(|value| collect_sections(value, output)),
        Value::Object(fields) => fields
            .values()
            .for_each(|value| collect_sections(value, output)),
        _ => {}
    }
}

pub(crate) fn parse_duration(label: &str) -> Option<u64> {
    let (minutes, seconds) = label.rsplit_once(':')?;
    let seconds: u64 = seconds.parse().ok()?;
    if seconds >= 60 {
        return None;
    }
    let minutes: u64 = if let Some((hours, minutes)) = minutes.split_once(':') {
        hours
            .parse::<u64>()
            .ok()?
            .checked_mul(60)?
            .checked_add(minutes.parse().ok()?)?
    } else {
        minutes.parse().ok()?
    };
    minutes
        .checked_mul(60)?
        .checked_add(seconds)?
        .checked_mul(1000)
}

fn parse_item(value: &Value) -> Option<Item> {
    for (renderer, id, title, artist) in RENDERERS {
        let Some(item) = value.get(renderer) else {
            continue;
        };
        let title = item
            .pointer(title)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())?;
        let artwork = artwork_url(item);
        let subtitle = item.pointer(artist);
        if let Some(id) = item
            .pointer(id)
            .and_then(Value::as_str)
            .filter(|id| valid_id(id))
        {
            return Some(Item::Song(Track {
                content: content_metadata(item),
                id: id.into(),
                title: title.into(),
                artist: artist_name(subtitle).into(),
                album: album_from_runs(subtitle),
                artwork,
                duration_ms: item.pointer("/fixedColumns/0/musicResponsiveListItemFixedColumnRenderer/text/runs/0/text")
                    .and_then(Value::as_str)
                    .and_then(parse_duration)
                    .or_else(|| subtitle?.as_array()?.iter().rev()
                        .find_map(|run| run.get("text").and_then(Value::as_str).and_then(parse_duration))),
            }));
        }

        let endpoint = [
            "/navigationEndpoint/browseEndpoint",
            "/onTap/browseEndpoint",
            "/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/navigationEndpoint/browseEndpoint",
        ].into_iter().find_map(|path| item.pointer(path))?;
        let id = endpoint["browseId"]
            .as_str()
            .filter(|id| valid_browse_id(id))?;
        let page_type = endpoint
            .pointer(
                "/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType",
            )
            .and_then(Value::as_str)
            .unwrap_or_default();
        let category = match page_type {
            "MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL" => Category::Artist,
            "MUSIC_PAGE_TYPE_ALBUM" | "MUSIC_PAGE_TYPE_AUDIOBOOK" => Category::Album,
            "MUSIC_PAGE_TYPE_PLAYLIST" => Category::Playlist,
            _ if id.starts_with("MPRE") => Category::Album,
            _ if id.starts_with("VL") || id.starts_with("SS") => Category::Playlist,
            _ if id.starts_with("UC") => Category::Artist,
            _ => return None,
        };
        let detail = subtitle
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|run| run["text"].as_str())
            .collect::<String>();
        return Some(Item::Browse {
            category,
            explicit: explicit_badge(item),
            id: id.into(),
            title: title.into(),
            detail,
            artwork,
        });
    }
    None
}

fn artwork_url(item: &Value) -> Option<String> {
    [
        "/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails",
        "/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails",
    ]
    .iter()
    .find_map(|path| item.pointer(path).and_then(Value::as_array))
    .and_then(|images| images.last())
    .and_then(|image| image["url"].as_str())
    .map(str::to_owned)
}

fn tracks(body: &Value) -> Vec<Track> {
    let mut output = Vec::new();
    collect(body, &mut HashSet::new(), &mut output);
    output
}

const RENDERERS: [(&str, &str, &str, &str); 3] = [
    (
        "musicResponsiveListItemRenderer",
        "/playlistItemData/videoId",
        "/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/text",
        "/flexColumns/1/musicResponsiveListItemFlexColumnRenderer/text/runs",
    ),
    (
        "musicCardShelfRenderer",
        "/onTap/watchEndpoint/videoId",
        "/title/runs/0/text",
        "/subtitle/runs",
    ),
    (
        "musicTwoRowItemRenderer",
        "/navigationEndpoint/watchEndpoint/videoId",
        "/title/runs/0/text",
        "/subtitle/runs",
    ),
];

fn collect(value: &Value, seen: &mut HashSet<String>, output: &mut Vec<Track>) {
    if let Some(Item::Song(track)) = parse_item(value)
        && seen.insert(track.id.clone())
    {
        output.push(track);
    }
    match value {
        Value::Array(items) => items.iter().for_each(|item| collect(item, seen, output)),
        Value::Object(fields) => fields.values().for_each(|item| collect(item, seen, output)),
        _ => {}
    }
}

fn album_from_runs(runs: Option<&Value>) -> Option<String> {
    runs?.as_array()?.iter().find_map(|run| {
        let endpoint = run.pointer("/navigationEndpoint/browseEndpoint")?;
        let is_album = endpoint["browseId"].as_str().is_some_and(|id| id.starts_with("MPRE"))
            || endpoint.pointer("/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
                .and_then(Value::as_str) == Some("MUSIC_PAGE_TYPE_ALBUM");
        is_album.then(|| run["text"].as_str()).flatten().map(str::to_owned)
    })
}

fn artist_name(runs: Option<&Value>) -> &str {
    let Some(runs) = runs.and_then(Value::as_array) else {
        return "";
    };
    if let Some(linked_artist) = runs.iter().find(|run| {
        run.pointer("/navigationEndpoint/browseEndpoint/browseId")
            .and_then(Value::as_str)
            .is_some_and(|id| id.starts_with("UC"))
    }) {
        return linked_artist["text"].as_str().unwrap_or_default();
    }
    runs.first()
        .and_then(|run| run["text"].as_str())
        .filter(|text| !matches!(*text, "Song" | "Video" | "Episode" | "Artist"))
        .unwrap_or_default()
}

pub fn valid_artwork_url(raw: &str) -> bool {
    url::Url::parse(raw).ok().is_some_and(|url| {
        url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.host_str().is_some_and(|host| {
                ["googleusercontent.com", "ggpht.com", "ytimg.com"]
                    .iter()
                    .any(|domain| {
                        host == *domain
                            || host
                                .strip_suffix(domain)
                                .is_some_and(|prefix| prefix.ends_with('.'))
                    })
            })
    })
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
}

#[cfg(test)]
mod tests {
    #[test]
    fn radio_skips_seed_invalid_rows_and_duplicate_ids() {
        let row = |id: &str| {
            json!({
                "videoId": id,
                "title": {"runs":[{"text":"Track title"}]},
                "shortBylineText":{"runs":[{"text":"Artist name"}]},
                "lengthText":{"runs":[{"text":"3:15"}]}
            })
        };
        let rows = [
            json!({"playlistPanelVideoRenderer": row("01234567890")}),
            json!({"playlistPanelVideoWrapperRenderer":{"primaryRenderer":{"playlistPanelVideoRenderer":row("ABCDEFGHIJK")}}}),
            json!({"playlistPanelVideoRenderer": row("ABCDEFGHIJK")}),
            json!({"playlistPanelVideoRenderer": row("invalid")}),
        ];
        let tracks = radio_tracks(&rows, "01234567890");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, "ABCDEFGHIJK");
        assert_eq!(tracks[0].duration_ms, Some(195_000));
    }

    #[test]
    #[ignore = "requires live access to YouTube Music"]
    fn live_radio_fetches_recommendations_for_a_track() {
        let seed = "4y33h81phKU";
        let tracks = radio(&client(), seed).unwrap();
        assert!(tracks.len() >= 2);
        assert!(tracks.iter().all(|track| track.id != seed));
    }

    use super::*;

    #[test]
    fn song_type_is_not_the_artist_name() {
        let runs = json!([{"text":"Song"}, {"text":" • "}, {"text":"Radiohead",
            "navigationEndpoint":{"browseEndpoint":{"browseId":"UC123"}}}]);
        assert_eq!(artist_name(Some(&runs)), "Radiohead");
        assert_eq!(
            artist_name(Some(&json!([{"text":"Song"}, {"text":"4:00"}]))),
            ""
        );
    }

    #[test]
    fn search_keeps_server_sections_and_classifies_browse_results() {
        let artist = json!({"musicCardShelfRenderer":{
            "title":{"runs":[{"text":"Artist A"}]},
            "onTap":{"browseEndpoint":{"browseId":"UCartist"}},
            "header":{"musicCardShelfBasicHeaderRenderer":{"title":{"runs":[{"text":"Top result"}]}}}
        }});
        let album = json!({"musicResponsiveListItemRenderer":{
            "flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{
                "text":"Album A","navigationEndpoint":{"browseEndpoint":{"browseId":"MPREb_example"}}
            }]}}}]
        }});
        let playlist = json!({"musicTwoRowItemRenderer":{
            "title":{"runs":[{"text":"Playlist A"}]},
            "navigationEndpoint":{"browseEndpoint":{"browseId":"VLplaylist"}}
        }});
        let result = sections(&json!([artist, {"musicShelfRenderer":{
            "title":{"runs":[{"text":"Albums and playlists"}]},
            "contents":[album.clone(), album, playlist]
        }}]));
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].title, "Top result");
        assert_eq!(result[0].items[0].category(), Category::Artist);
        assert_eq!(result[1].title, "Albums and playlists");
        assert_eq!(
            result[1]
                .items
                .iter()
                .map(Item::category)
                .collect::<Vec<_>>(),
            vec![Category::Album, Category::Playlist]
        );
    }

    #[test]
    fn keeps_playable_tracks_and_removes_duplicates() {
        let item = json!({"musicTwoRowItemRenderer":{
            "navigationEndpoint":{"watchEndpoint":{"videoId":"dQw4w9WgXcQ"}},
            "title":{"runs":[{"text":"Song"}]}, "subtitle":{"runs":[{"text":"Example Band"}]}
        }});
        let invalid = json!({"musicCardShelfRenderer":{
            "onTap":{"watchEndpoint":{"videoId":"../../test?"}}, "title":{"runs":[{"text":"Invalid"}]}
        }});
        let result = tracks(&json!([item.clone(), item, invalid]));
        assert_eq!(
            result,
            vec![Track {
                content: Default::default(),
                id: "dQw4w9WgXcQ".into(),
                title: "Song".into(),
                artist: "Example Band".into(),
                artwork: None,
                album: None,
                duration_ms: None,
            }]
        );
    }
}

#[cfg(test)]
mod paging_tests {
    use super::*;

    fn row(id: &str) -> Value {
        json!({"musicResponsiveListItemRenderer": {
            "playlistItemData": {"videoId": id},
            "flexColumns": [
                {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Test title"}]}}},
                {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Test artist"}]}}}
            ]
        }})
    }
    fn next(token: &str) -> Value {
        json!([{"nextContinuationData":{"continuation":token}}])
    }
    fn shelf(title: &str, id: &str) -> Value {
        json!({"musicCarouselShelfRenderer":{"header":{"musicCarouselShelfBasicHeaderRenderer":{"title":{"runs":[{"text":title}]}}},"contents":[row(id)]}})
    }
    #[test]
    fn home_continuation_preserves_sections_and_stops_repeated_tokens() {
        let mut sections = super::sections(&shelf("Mix", "abcdefghijk"));
        let mut paging = Paging::new(context_cursor(
            &json!({"responseContext":{"visitorData":"visitor-a"}}),
            Some("one".into()),
        ));
        let page = continuation_page(
            &json!({"continuationContents":{"sectionListContinuation":{
                "contents":[shelf("Mix","abcdefghijk"),shelf("Mix","lmnopqrstuv"),shelf("Fresh","12345678901")],
                "continuations":next("two")
            }}}),
            true,
        );
        paging.append(&mut sections, page, true);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].items.len(), 2);
        assert_eq!(paging.next.as_ref().map(|c| c.token.as_str()), Some("two"));
        let page = continuation_page(
            &json!({"continuationContents":{"sectionListContinuation":{
                "contents":[shelf("Mix","98765432109")],"continuations":next("one")
            }}}),
            true,
        );
        paging.append(&mut sections, page, true);
        assert_eq!(sections[0].items.len(), 3);
        assert_eq!(paging.next, None);
    }
    #[test]
    fn filtered_search_keeps_shelf_token_and_deduplicates_continuation() {
        let body = json!({"contents":{"tabbedSearchResultsRenderer":{"tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[
            {"musicShelfRenderer":{"contents":[row("abcdefghijk")],"continuations":next("next-page")}},
            {"itemSectionRenderer":{"contents":[row("lmnopqrstuv")]}}
        ]}}}}]}}});
        let mut page = filtered_page(&body);
        assert_eq!(page.sections.iter().flat_map(|s| &s.items).count(), 2);
        let mut paging = Paging::new(page.continuation.take());
        assert_eq!(
            paging.next.as_ref().map(|c| c.token.as_str()),
            Some("next-page")
        );
        let next_page = continuation_page(
            &json!({"continuationContents":{"musicShelfContinuation":{
                "contents":[row("abcdefghijk"),row("12345678901")],"continuations":next("another")
            }}}),
            false,
        );
        paging.append(&mut page.sections, next_page, false);
        assert_eq!(page.sections.iter().flat_map(|s| &s.items).count(), 3);
        assert_eq!(
            paging.next.as_ref().map(|c| c.token.as_str()),
            Some("another")
        );
        let empty = continuation_page(
            &json!({"continuationContents":{"musicShelfContinuation":{
                "contents":[],"continuations":next("ignored")
            }}}),
            false,
        );
        assert_eq!(empty.continuation, None);
    }
    #[test]
    fn modern_continuation_action_and_page_limit_are_bounded() {
        let response = json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{"continuationItems":[row("abcdefghijk"),
            {"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"two"}}}}
        ]}}]});
        let page = continuation_page(&response, false);
        assert_eq!(
            page.continuation.as_ref().map(|c| c.token.as_str()),
            Some("two")
        );
        let mut paging = Paging::new(context_cursor(&json!({}), Some("first".into())));
        let mut sections = Vec::new();
        for n in 0..12 {
            let page = CatalogPage {
                sections: vec![Section {
                    title: "More".into(),
                    items: vec![parse_item(&row(&format!("{n:011}"))).unwrap()],
                }],
                continuation: context_cursor(&json!({}), Some(format!("page-{n}"))),
            };
            paging.append(&mut sections, page, false);
        }
        assert_eq!(paging.next, None);
        assert_eq!(sections.iter().flat_map(|s| &s.items).count(), 12);
        assert!(valid_cursor(&json!("x".repeat(8193))).is_none());
    }
}

#[cfg(test)]
#[test]
#[ignore = "live public catalog metadata only; no playback"]
fn live_metadata_continuation_shapes() {
    let agent = client();
    fn inspect(agent: &ureq::Agent, home: bool, token: &Continuation, first: usize) {
        let page = more_metadata(agent, home, token).unwrap();
        let count: usize = page.sections.iter().map(|s| s.items.len()).sum();
        println!(
            "home={home} initial_items={first} next_items={count} has_next={}",
            page.continuation.is_some()
        );
        assert!(
            count > 0,
            "server supplied a cursor but no metadata was parsed"
        );
    }
    let (_, home_sections, _, token) = home(&agent, None).unwrap();
    if let Some(token) = token {
        inspect(
            &agent,
            true,
            &token,
            home_sections.iter().map(|s| s.items.len()).sum(),
        );
    } else {
        println!("No Home cursor supplied by server");
    }
    let page = search_category(&agent, "ambient", Category::Song).unwrap();
    if let Some(token) = page.continuation {
        inspect(
            &agent,
            false,
            &token,
            page.sections.iter().map(|s| s.items.len()).sum(),
        );
    } else {
        println!("No filtered-search cursor supplied by server");
    }
}

#[cfg(test)]
mod content_filter_tests {
    use super::*;

    fn song(kind: Option<&str>, explicit: bool) -> Item {
        let mut renderer = json!({
            "title": {"runs":[{"text":"Synthetic song"}]},
            "navigationEndpoint":{"watchEndpoint":{"videoId":"example0001"}},
        });
        if let Some(kind) = kind {
            renderer["navigationEndpoint"]["watchEndpoint"]["watchEndpointMusicSupportedConfigs"] =
                json!({"watchEndpointMusicConfig":{"musicVideoType":kind}});
        }
        if explicit {
            renderer["badges"] =
                json!([{"musicInlineBadgeRenderer":{"icon":{"iconType":"MUSIC_EXPLICIT_BADGE"}}}]);
        }
        parse_item(&json!({"musicTwoRowItemRenderer":renderer})).unwrap()
    }

    #[test]
    fn preferences_hide_only_marked_items_and_keep_unknown_metadata() {
        let audio = song(Some("MUSIC_VIDEO_TYPE_ATV"), false);
        let video = song(Some("MUSIC_VIDEO_TYPE_OMV"), false);
        let marked = song(Some("MUSIC_VIDEO_TYPE_ATV"), true);
        let unknown = song(None, false);
        let all = [&audio, &video, &marked, &unknown];
        assert!(
            all.iter()
                .all(|item| ContentFilters::default().allows(item))
        );
        let explicit = ContentFilters {
            hide_explicit: true,
            ..Default::default()
        };
        assert!(explicit.allows(&video));
        assert!(!explicit.allows(&marked));
        let video_filter = ContentFilters {
            hide_video_songs: true,
            ..Default::default()
        };
        assert!(video_filter.allows(&marked));
        assert!(!video_filter.allows(&video));
        assert!(video_filter.allows(&unknown));
        let combined = ContentFilters {
            hide_explicit: true,
            hide_video_songs: true,
            hide_youtube_shorts: true,
        };
        assert!(combined.allows(&audio));
        assert!(combined.allows(&unknown));
        assert!(!combined.allows(&video));
        assert!(!combined.allows(&marked));
        let Item::Song(track) = unknown else {
            panic!("not a song")
        };
        assert_eq!(track.content.explicit, None);
        assert_eq!(track.content.music_video_type, None);
    }

    #[test]
    fn browse_album_explicit_and_shorts_ids_match_original_predicates() {
        let browse = |id: &str| {
            parse_item(&json!({"musicTwoRowItemRenderer":{
                "title":{"runs":[{"text":"Synthetic item"}]},
                "navigationEndpoint":{"browseEndpoint":{"browseId":id}},
                "badges":[{"musicInlineBadgeRenderer":{"icon":{"iconType":"MUSIC_EXPLICIT_BADGE"}}}]
            }}))
            .unwrap()
        };
        let filter = ContentFilters {
            hide_explicit: true,
            hide_youtube_shorts: true,
            ..Default::default()
        };
        assert!(!filter.allows(&browse("MPREalbum")));
        assert!(!filter.allows(&browse("VLSSshorts")));
        assert!(!filter.allows(&browse("SSshorts")));
        assert!(filter.allows(&browse("VLregular")));
        assert!(filter.allows(&browse("UCartist")));
    }

    #[test]
    fn overlay_metadata_takes_priority_and_legacy_tracks_remain_readable() {
        let renderer = json!({
            "navigationEndpoint":{"watchEndpoint":{"watchEndpointMusicSupportedConfigs":{"watchEndpointMusicConfig":{"musicVideoType":"MUSIC_VIDEO_TYPE_ATV"}}}},
            "overlay":{"musicItemThumbnailOverlayRenderer":{"content":{"musicPlayButtonRenderer":{"playNavigationEndpoint":{
                "watchEndpoint":{"watchEndpointMusicSupportedConfigs":{"watchEndpointMusicConfig":{"musicVideoType":"MUSIC_VIDEO_TYPE_OMV"}}}
            }}}}}
        });
        assert_eq!(
            content_metadata(&renderer).music_video_type.as_deref(),
            Some("MUSIC_VIDEO_TYPE_OMV")
        );
        let old: Track = serde_json::from_value(
            json!({"id":"example0001", "title":"Synthetic", "artist":"Unknown"}),
        )
        .unwrap();
        assert_eq!(old.content, ContentMetadata::default());
        let settings: ContentFilters = serde_json::from_value(json!({})).unwrap();
        assert_eq!(settings, ContentFilters::default());
        let settings = ContentFilters {
            hide_explicit: true,
            hide_video_songs: false,
            hide_youtube_shorts: true,
        };
        assert_eq!(
            serde_json::from_value::<ContentFilters>(serde_json::to_value(settings).unwrap())
                .unwrap(),
            settings
        );
    }
}
