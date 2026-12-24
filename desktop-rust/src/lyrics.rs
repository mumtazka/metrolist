use crate::{catalog::Track, studio};
use eframe::egui::{self, Color32, RichText};
use serde::Deserialize;
use std::io::Read;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LyricsResponse {
    track_name: Option<String>,
    artist_name: Option<String>,
    album_name: Option<String>,
    duration: Option<f64>,
    instrumental: Option<bool>,
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
    lyricsfile: serde_json::Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookupError {
    Missing,
    Instrumental,
    RateLimited,
    Unavailable,
    InvalidResponse,
}

impl std::fmt::Display for LookupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Missing => "No matching lyrics found on LRCLIB.",
            Self::Instrumental => "LRCLIB marks this recording as instrumental.",
            Self::RateLimited => "LRCLIB is rate limiting requests. Try again later.",
            Self::Unavailable => "Could not reach LRCLIB. Try again.",
            Self::InvalidResponse => "LRCLIB returned an unexpected response. Try again.",
        })
    }
}

pub enum Lyrics {
    Synced(std::sync::Arc<[Line]>),
    Plain(String),
}

pub fn load(
    agent: &ureq::Agent,
    track: &Track,
    duration: Option<f64>,
) -> Result<Lyrics, LookupError> {
    let request = |endpoint: &str| {
        agent
            .get(&format!("https://lrclib.net/api/{endpoint}"))
            .set(
                "User-Agent",
                concat!(
                    "Metrolist Desktop/",
                    env!("CARGO_PKG_VERSION"),
                    " (https://github.com/mumtazka/metrolist)"
                ),
            )
            .set("Accept", "application/json")
    };
    let duration = duration
        .or_else(|| track.duration_ms.map(|ms| ms as f64 / 1000.0))
        .filter(|seconds| (1.0..=3600.0).contains(seconds));
    let mut track = track.clone();
    clean_video_metadata(&mut track);
    let signature = |endpoint, artist: &str| {
        request(endpoint)
            .query("track_name", &track.title)
            .query("artist_name", artist)
    };
    let exact = duration.map(|seconds| {
        let mut request =
            signature("get-cached", &track.artist).query("duration", &seconds.to_string());
        if let Some(album) = &track.album {
            request = request.query("album_name", album);
        }
        decode::<LyricsResponse>(request).and_then(into_lyrics)
    });
    if exact
        .as_ref()
        .is_some_and(|result| result.as_ref().is_ok_and(Lyrics::has_words))
    {
        return exact.expect("word-synced result");
    }
    let search = |artist: &str| {
        decode(signature("search", artist)).and_then(|candidates| {
            select_record(candidates, &track, duration).ok_or(LookupError::Missing)
        })
    };
    let mut search_result = search(&track.artist);
    if let Some((lead, _)) = track.artist.split_once(',')
        && search_result
            .as_ref()
            .is_err_and(|error| *error == LookupError::Missing)
    {
        search_result = search(lead.trim());
    }
    match (exact, search_result) {
        (_, Ok(lyrics)) if lyrics.has_words() => Ok(lyrics),
        (Some(Ok(lyrics @ Lyrics::Synced(_))), _) => Ok(lyrics),
        (_, Ok(lyrics @ Lyrics::Synced(_))) => Ok(lyrics),
        (Some(Ok(lyrics)), _) | (_, Ok(lyrics)) => Ok(lyrics),
        (Some(Err(LookupError::Instrumental)), _) => Err(LookupError::Instrumental),
        (_, Err(LookupError::Missing)) => {
            let candidates = decode(request("search").query("q", &track.title))?;
            select_record(candidates, &track, duration).ok_or(LookupError::Missing)
        }
        (_, Err(error)) => Err(error),
    }
}

fn clean_video_metadata(track: &mut Track) {
    let title = track.title.trim();
    let without_label = [
        " (official music video)",
        " (official video)",
        " (official audio)",
        " (lyric video)",
        " (lyrics)",
        " [official music video]",
        " [official audio]",
        " [lyrics]",
        " - official music video",
        " - official audio",
    ]
    .into_iter()
    .find_map(|suffix| {
        let prefix = title.get(..title.len().checked_sub(suffix.len())?)?;
        title[prefix.len()..]
            .eq_ignore_ascii_case(suffix)
            .then_some(prefix.trim())
    })
    .unwrap_or(title);
    let artist = track.artist.trim();
    let clean_artist = artist
        .strip_suffix(" - Topic")
        .or_else(|| artist.strip_suffix("VEVO"));
    if (clean_artist.is_some() || artist.is_empty())
        && let Some((by, name)) = without_label.split_once(" - ")
        && !by.trim().is_empty()
        && !name.trim().is_empty()
    {
        track.artist = by.trim().to_owned();
        track.title = name.trim().to_owned();
    } else {
        track.title = without_label.to_owned();
        if let Some(artist) = clean_artist {
            track.artist = artist.trim().to_owned();
        }
    }
}

impl Lyrics {
    fn has_words(&self) -> bool {
        matches!(self, Self::Synced(lines) if lines.iter().any(|line| !line.words.is_empty()))
    }

    fn quality(&self) -> u8 {
        if self.has_words() {
            3
        } else if matches!(self, Self::Synced(_)) {
            2
        } else {
            1
        }
    }
}

fn select_record(
    candidates: Vec<serde_json::Value>,
    track: &Track,
    duration: Option<f64>,
) -> Option<Lyrics> {
    let normalized = |text: &str| {
        text.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let title = normalized(&track.title);
    let artist = normalized(&track.artist);
    let lead = normalized(track.artist.split(',').next().unwrap_or_default());
    let album = track.album.as_deref().map(normalized);
    candidates
        .into_iter()
        .filter_map(|value| serde_json::from_value::<LyricsResponse>(value).ok())
        .filter_map(|record| {
            if normalized(record.track_name.as_deref()?) != title {
                return None;
            }
            let by = normalized(record.artist_name.as_deref()?);
            let artist_score = if !artist.is_empty() && by == artist {
                0.0
            } else if !lead.is_empty() && (by == lead || (lead.len() >= 4 && by.starts_with(&lead)))
            {
                4.0
            } else {
                return None;
            };
            let difference = match (duration, record.duration.filter(|value| *value > 0.0)) {
                (Some(wanted), Some(actual)) if (wanted - actual).abs() > 12.0 => return None,
                (Some(wanted), Some(actual)) => (wanted - actual).abs(),
                (Some(_), None) => 15.0,
                _ => 0.0,
            };
            let same_album = record
                .album_name
                .as_deref()
                .map(normalized)
                .zip(album.as_ref())
                .is_some_and(|(actual, wanted)| actual == *wanted);
            let lyrics = into_lyrics(record).ok()?;
            let timing_score = match (lyrics.quality(), difference) {
                (3, 0.0..=5.0) => -6.0,
                (2 | 3, _) => 0.0,
                _ => 2.0,
            };
            let album_score = if same_album { -1.0 } else { 0.0 };
            Some((
                difference + artist_score + timing_score + album_score,
                lyrics,
            ))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, lyrics)| lyrics)
}

fn into_lyrics(record: LyricsResponse) -> Result<Lyrics, LookupError> {
    if record.instrumental == Some(true) {
        return Err(LookupError::Instrumental);
    }
    let mut file_lines = record
        .lyricsfile
        .as_str()
        .map_or_else(Vec::new, parse_lyricsfile);
    if file_lines.iter().any(|line| !line.words.is_empty()) {
        return Ok(Lyrics::Synced(file_lines.into()));
    }
    if let Some(synced) = record.synced_lyrics {
        let lines = parse_lrc(&synced);
        if !lines.is_empty()
            && (file_lines.is_empty() || lines.iter().any(|line| !line.words.is_empty()))
        {
            file_lines = lines;
        }
    }
    if !file_lines.is_empty() {
        return Ok(Lyrics::Synced(file_lines.into()));
    }
    record
        .plain_lyrics
        .filter(|text| !text.trim().is_empty())
        .map(Lyrics::Plain)
        .ok_or(LookupError::Missing)
}

#[derive(Deserialize)]
struct Lyricsfile {
    lines: Vec<FileLine>,
}

#[derive(Deserialize)]
struct FileLine {
    start_ms: Option<u64>,
    end_ms: Option<u64>,
    text: String,
    words: Option<Vec<FileWord>>,
}

#[derive(Deserialize)]
struct FileWord {
    start_ms: u64,
    end_ms: Option<u64>,
    text: String,
}

fn parse_lyricsfile(source: &str) -> Vec<Line> {
    let Ok(file) = serde_yaml_ng::from_str::<Lyricsfile>(source) else {
        return Vec::new();
    };
    let seconds = |ms| ms as f64 / 1000.0;
    let mut lines = file
        .lines
        .into_iter()
        .filter_map(|line| {
            let time = seconds(line.start_ms?);
            let words = line
                .words
                .unwrap_or_default()
                .into_iter()
                .map(|word| Word {
                    start: seconds(word.start_ms),
                    end: word.end_ms.map(seconds),
                    text: word.text,
                })
                .collect();
            Some(Line {
                time,
                end: line.end_ms.map(seconds),
                text: line.text,
                words,
            })
        })
        .collect::<Vec<_>>();
    prepare_lines(&mut lines);
    lines
}

fn decode<T: serde::de::DeserializeOwned>(request: ureq::Request) -> Result<T, LookupError> {
    let response = request.call().map_err(|error| match error {
        ureq::Error::Status(404, _) => LookupError::Missing,
        ureq::Error::Status(429, _) => LookupError::RateLimited,
        _ => LookupError::Unavailable,
    })?;
    if !response
        .content_type()
        .eq_ignore_ascii_case("application/json")
    {
        return Err(LookupError::InvalidResponse);
    }
    serde_json::from_reader(response.into_reader().take(4_000_000))
        .map_err(|_| LookupError::InvalidResponse)
}

pub fn sync_offset(lines: &[Line], position: f64, offset: f64) -> f64 {
    let index = lines
        .partition_point(|line| line.time <= position + offset)
        .saturating_sub(1);
    lines
        .get(index)
        .map_or(offset, |line| (line.time - position).clamp(-5.0, 5.0))
}

#[derive(Debug, PartialEq)]
pub struct Line {
    pub time: f64,
    end: Option<f64>,
    pub text: String,
    pub words: Vec<Word>,
}

#[derive(Debug, PartialEq)]
pub struct Word {
    pub start: f64,
    pub end: Option<f64>,
    pub text: String,
}

#[cfg(debug_assertions)]
pub fn qa_lyrics() -> Lyrics {
    Lyrics::Synced(
        [
            "A quiet morning in the city",
            "Light moves across the window",
            "Every moment finds a rhythm",
            "We follow the sound together",
            "The chorus is almost here",
            "A synthetic lyric for UI testing",
            "Keep the music moving",
        ]
        .iter()
        .enumerate()
        .map(|(i, text)| Line {
            time: i as f64 * 5.0,
            end: Some((i + 1) as f64 * 5.0),
            text: (*text).into(),
            words: Vec::new(),
        })
        .collect(),
    )
}

pub fn active_line(lines: &[Line], position: f64) -> Option<usize> {
    lines
        .partition_point(|line| line.time <= position)
        .checked_sub(1)
}

pub fn active_word(line: &Line, position: f64) -> Option<usize> {
    let i = line
        .words
        .partition_point(|word| word.start <= position)
        .checked_sub(1)?;
    line.words[i]
        .end
        .is_none_or(|end| position < end)
        .then_some(i)
}

fn prepare_lines(lines: &mut [Line]) {
    lines.sort_by(|a, b| a.time.total_cmp(&b.time));
    for i in 0..lines.len() {
        let next_line = lines.get(i + 1).map(|line| line.time);
        let line = &mut lines[i];
        line.words.sort_by(|a, b| a.start.total_cmp(&b.start));
        for j in 0..line.words.len() {
            let next = line.words.get(j + 1).map(|word| word.start);
            let word = &mut line.words[j];
            word.end = word
                .end
                .filter(|end| *end > word.start)
                .or(next)
                .or(line.end)
                .or(next_line)
                .filter(|end| *end > word.start);
        }
    }
}

fn timestamp(tag: &str) -> Option<f64> {
    let (minutes, seconds) = tag.split_once(':')?;
    let minutes: u32 = minutes.parse().ok()?;
    let seconds: f64 = seconds.parse().ok()?;
    (0.0..60.0)
        .contains(&seconds)
        .then_some(f64::from(minutes) * 60.0 + seconds)
}

fn parse_lrc(source: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let offset = source
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("[offset:")?
                .strip_suffix(']')?
                .trim()
                .parse::<i32>()
                .ok()
        })
        .map_or(0.0, |ms| f64::from(ms) / 1000.0);
    for line in source.lines() {
        let mut rest = line.trim_start().trim_start_matches('\u{feff}');
        let mut times = Vec::new();
        while let Some((tag, text)) = rest.strip_prefix('[').and_then(|line| line.split_once(']')) {
            let Some(time) = timestamp(tag) else { break };
            times.push(time);
            rest = text;
        }
        if times.is_empty() {
            continue;
        }
        let mut text = String::new();
        let mut words: Vec<Word> = Vec::new();
        while let Some((prefix, suffix)) = rest.split_once('<') {
            let Some((tag, tail)) = suffix.split_once('>') else {
                break;
            };
            let Some(time) = timestamp(tag) else { break };
            text.push_str(prefix);
            if let Some(word) = words.last_mut() {
                word.text.push_str(prefix);
                word.end = Some(time);
            } else if !prefix.trim().is_empty() {
                words.push(Word {
                    start: times[0],
                    end: Some(time),
                    text: prefix.to_owned(),
                });
            }
            words.push(Word {
                start: time,
                end: None,
                text: String::new(),
            });
            rest = tail;
        }
        text.push_str(rest);
        if let Some(word) = words.last_mut() {
            word.text.push_str(rest);
        }
        words.retain(|word| !word.text.trim().is_empty());
        let first = times[0];
        for time in times {
            let shift = time - first - offset;
            lines.push(Line {
                time: (time - offset).max(0.0),
                end: None,
                text: text.trim().to_owned(),
                words: words
                    .iter()
                    .map(|word| Word {
                        start: (word.start + shift).max(0.0),
                        end: word.end.map(|end| (end + shift).max(0.0)),
                        text: word.text.clone(),
                    })
                    .collect(),
            });
        }
    }
    prepare_lines(&mut lines);
    lines
}

#[derive(Default)]
pub struct ViewAction {
    pub close: bool,
    pub resync: bool,
    pub seek: Option<f64>,
}

#[derive(Clone, Copy)]
struct LyricFade {
    from: f32,
    to: f32,
    started: f64,
}

impl LyricFade {
    fn at(self, now: f64) -> f32 {
        let fraction = ((now - self.started) / 0.30).clamp(0.0, 1.0) as f32;
        egui::lerp(
            self.from..=self.to,
            crate::theme::fast_out_slow_in(fraction),
        )
    }
}

fn lyric_fade(ui: &egui::Ui, id: egui::Id, target: f32, animate: bool) -> f32 {
    let now = ui.input(|input| input.time);
    let value = ui.data_mut(|data| {
        let stationary = LyricFade {
            from: target,
            to: target,
            started: now,
        };
        let previous = data.get_temp::<LyricFade>(id).unwrap_or(stationary);
        let next = if !animate {
            stationary
        } else if previous.to != target {
            LyricFade {
                from: previous.at(now),
                to: target,
                started: now,
            }
        } else {
            previous
        };
        data.insert_temp(id, next);
        next
    });
    if (value.from - value.to).abs() > f32::EPSILON && now - value.started < 0.30 {
        ui.ctx().request_repaint();
    }
    value.at(now)
}

// Critically damped MediumLow spring, normalized over the visible settling time.
fn lyric_spring(fraction: f32) -> f32 {
    if fraction >= 1.0 {
        return 1.0;
    }
    let phase = fraction * 7.071_068;
    1.0 - (1.0 + phase) * (-phase).exp()
}

fn lyric_follow_delta(row_top: f32, viewport: egui::Rect) -> f32 {
    // Compose scrolls to the active row with a -180dp offset. On a small
    // viewport, keep the line visible rather than always targeting 180px.
    viewport.top() + 180.0_f32.min(viewport.height() * 0.65) - row_top
}

#[allow(clippy::too_many_arguments)]
pub fn view(
    ui: &mut egui::Ui,
    result: Option<&Result<Lyrics, LookupError>>,
    loading: bool,
    song: &str,
    artist: &str,
    theme: Color32,
    timing: (f64, f64, f32),
    options: &crate::desktop_options::Options,
    drawer: bool,
) -> ViewAction {
    let (position, offset, chrome) = timing;
    let theme = if options.neutral {
        Color32::from_gray(220)
    } else {
        theme
    };
    let mut action = ViewAction::default();
    let palette = crate::theme::palette(ui.ctx());
    let ink = if drawer { palette.text } else { Color32::WHITE };
    let subdued = if drawer {
        palette.muted
    } else {
        Color32::from_gray(160)
    };
    let rect = ui.max_rect();
    let top = Color32::from_rgb(
        (10.0 + theme.r() as f32 * 0.22).min(51.0) as u8,
        (10.0 + theme.g() as f32 * 0.22).min(51.0) as u8,
        (10.0 + theme.b() as f32 * 0.22).min(51.0) as u8,
    );
    let mut background = egui::Mesh::default();
    let colors = [
        top,
        Color32::from_rgb(
            (top.r() as f32 * 0.45) as u8,
            (top.g() as f32 * 0.45) as u8,
            (top.b() as f32 * 0.45) as u8,
        ),
        Color32::from_gray(14),
    ];
    for (index, color) in colors.into_iter().enumerate() {
        let y = rect.top() + rect.height() * index as f32 / 2.0;
        background.colored_vertex(egui::pos2(rect.left(), y), color);
        background.colored_vertex(egui::pos2(rect.right(), y), color);
    }
    background
        .indices
        .extend([0, 1, 2, 2, 1, 3, 2, 3, 4, 4, 3, 5]);
    if !drawer {
        ui.painter().add(background);
    }

    let has_sync = matches!(result, Some(Ok(Lyrics::Synced(_))));
    let content = rect.shrink2(egui::vec2(
        if drawer {
            14.0
        } else {
            56.0_f32.min(rect.width() * 0.12)
        },
        0.0,
    ));
    let resync_id = ui.id().with(("resync-lyrics-scroll", song, artist));
    let resynced = ui
        .data_mut(|data| data.remove_temp::<bool>(resync_id))
        .unwrap_or(false);
    let animated = options.animations;
    let top_padding = if drawer {
        80.0
    } else {
        egui::lerp(40.0..=80.0, chrome)
    };
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(content),
        |ui| match result {
            Some(Ok(Lyrics::Synced(lines))) => {
                let time = position + offset;
                let index = active_line(lines, time);
                let follow = ui.id().with(("follow-lyrics", song, artist));
                let previous = ui.data_mut(|data| {
                    let previous = data.get_temp::<(Option<usize>, bool)>(follow);
                    data.insert_temp(follow, (index, options.auto_scroll));
                    previous
                });
                egui::ScrollArea::vertical()
                    .id_salt((song, artist))
                    .animated(animated)
                    .show(ui, |ui| {
                        ui.set_width(content.width());
                        ui.add_space(top_padding);
                        for (i, line) in lines.iter().enumerate() {
                            let current = index == Some(i);
                            let emphasis = if animated {
                                ui.ctx().animate_bool_with_time_and_easing(
                                    ui.id().with(("lyric-scale", i)),
                                    current,
                                    0.5,
                                    lyric_spring,
                                )
                            } else {
                                f32::from(current)
                            };
                            let text = if line.text.is_empty() {
                                "♪"
                            } else {
                                &line.text
                            };
                            let size = if drawer {
                                (options.text_size as f32).clamp(18.0, 30.0)
                            } else {
                                options.text_size as f32
                            } + if current { 2.0 } else { 0.0 };
                            let mut job = egui::text::LayoutJob::default();
                            let mut append = |text, color| {
                                job.append(
                                    text,
                                    0.0,
                                    egui::TextFormat {
                                        font_id: egui::FontId::new(size, studio::bold_family()),
                                        line_height: Some(size * options.spacing as f32 / 100.0),
                                        color,
                                        ..Default::default()
                                    },
                                );
                            };
                            if current && options.word_sync && !line.words.is_empty() {
                                let active = active_word(line, time);
                                for (i, word) in line.words.iter().enumerate() {
                                    append(
                                        &word.text,
                                        if active == Some(i) {
                                            ink
                                        } else if word.start <= time {
                                            theme
                                        } else {
                                            subdued
                                        },
                                    );
                                }
                            } else {
                                append(text, ink);
                            }
                            job.halign = options.alignment;
                            job.wrap.max_width = ui.available_width().max(1.0);
                            let galley = ui.fonts(|fonts| fonts.layout_job(job));
                            let (row, response) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), galley.size().y + 16.0),
                                if options.click_seek {
                                    egui::Sense::click()
                                } else {
                                    egui::Sense::hover()
                                },
                            );
                            response.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text)
                            });
                            if ui.is_rect_visible(row) {
                                let response =
                                    response.clone().on_hover_cursor(if options.click_seek {
                                        egui::CursorIcon::PointingHand
                                    } else {
                                        egui::CursorIcon::Default
                                    });
                                let target = if current {
                                    1.0
                                } else if response.hovered() || response.has_focus() {
                                    0.80
                                } else {
                                    0.38
                                };
                                let alpha =
                                    lyric_fade(ui, follow.with(("ink", i)), target, animated);
                                let position = egui::pos2(
                                    egui::lerp(row.x_range(), options.alignment.to_factor()),
                                    row.top() + 8.0,
                                );
                                let mut glyphs =
                                    egui::epaint::TextShape::new(position, galley, Color32::WHITE)
                                        .with_opacity_factor(alpha);
                                let scale = 1.0 + 0.02 * emphasis;
                                if scale != 1.0 {
                                    let pivot = egui::pos2(position.x, row.center().y);
                                    glyphs.transform(egui::emath::TSTransform::new(
                                        pivot.to_vec2() * (1.0 - scale),
                                        scale,
                                    ));
                                }
                                ui.painter().add(glyphs);
                            }
                            if response.clicked() {
                                action.seek = Some(line.time);
                            }
                            if current
                                && ((options.auto_scroll && previous != Some((index, true)))
                                    || resynced)
                            {
                                ui.scroll_with_delta_animation(
                                    egui::vec2(0.0, lyric_follow_delta(row.top(), content)),
                                    egui::style::ScrollAnimation::new(
                                        1000.0,
                                        egui::Rangef::new(0.18, 0.42),
                                    ),
                                );
                            }
                            ui.add_space(4.0);
                        }
                        attribution(ui);
                        ui.add_space(260.0_f32.max((content.height() - 180.0).min(420.0)));
                    });
            }
            Some(Ok(Lyrics::Plain(text))) => {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.set_width(content.width());
                    ui.add_space(top_padding);
                    for line in text.lines() {
                        text_row(
                            ui,
                            line,
                            options,
                            if drawer {
                                palette.text
                            } else {
                                Color32::from_gray(204)
                            },
                        );
                    }
                    attribution(ui);
                });
            }
            _ => {
                ui.with_layout(
                    egui::Layout::centered_and_justified(egui::Direction::TopDown),
                    |ui| {
                        ui.vertical_centered(|ui| {
                            if result.is_none() && loading {
                                ui.add(egui::Spinner::new().size(36.0));
                                ui.label(
                                    RichText::new("Loading lyrics…").color(Color32::from_gray(180)),
                                );
                            } else {
                                let (badge, _) = ui.allocate_exact_size(
                                    egui::Vec2::splat(72.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(
                                    badge.center(),
                                    36.0,
                                    Color32::from_white_alpha(20),
                                );
                                studio::icon(
                                    ui.painter(),
                                    badge.center(),
                                    "lyrics",
                                    Color32::from_gray(160),
                                );
                                ui.add_space(20.0);
                                ui.label(
                                    RichText::new(match result {
                                        Some(Err(LookupError::Missing)) => "No lyrics found",
                                        Some(Err(LookupError::Instrumental)) => {
                                            "Instrumental track"
                                        }
                                        Some(Err(_)) => "Couldn't load lyrics",
                                        _ => "Track info unavailable",
                                    })
                                    .size(22.0)
                                    .family(studio::bold_family())
                                    .color(Color32::from_gray(225)),
                                );
                                if let Some(Err(error)) = result {
                                    ui.label(
                                        RichText::new(error.to_string())
                                            .color(Color32::from_gray(160)),
                                    );
                                    if !matches!(
                                        error,
                                        LookupError::Missing | LookupError::Instrumental
                                    ) && ui.button("Retry").clicked()
                                    {
                                        action.resync = true;
                                    }
                                }
                                ui.label(
                                    RichText::new(format!("{song} • {artist}"))
                                        .color(Color32::from_gray(160)),
                                );
                            }
                        });
                    },
                );
            }
        },
    );
    if chrome > 0.0 && !drawer {
        let edge = 60.0_f32.min(rect.height());
        let mut fade = egui::Mesh::default();
        let tint = top.gamma_multiply(0.85 * chrome);
        fade.colored_vertex(rect.left_top(), tint);
        fade.colored_vertex(rect.right_top(), tint);
        fade.colored_vertex(
            egui::pos2(rect.left(), rect.top() + edge),
            Color32::TRANSPARENT,
        );
        fade.colored_vertex(
            egui::pos2(rect.right(), rect.top() + edge),
            Color32::TRANSPARENT,
        );
        fade.indices.extend([0, 1, 2, 2, 1, 3]);
        ui.painter().add(fade);
    }
    let header = rect.shrink2(egui::vec2(24.0, 24.0));
    if drawer {
        let card = egui::Rect::from_min_size(
            rect.min + egui::vec2(12.0, 12.0),
            egui::vec2((rect.width() - 24.0).max(1.0), 52.0),
        );
        ui.painter().rect_filled(card, 16, palette.high);
        ui.painter().text(
            card.left_center() + egui::vec2(14.0, 0.0),
            egui::Align2::LEFT_CENTER,
            "Lyrics",
            egui::FontId::new(17.0, studio::bold_family()),
            palette.text,
        );
        for (distance, glyph, label, is_close, enabled) in [
            (23.0, "Close", "Close lyrics", true, true),
            (
                65.0,
                "Refresh",
                "Sync or retry lyrics",
                false,
                has_sync || matches!(result, Some(Err(_))),
            ),
        ] {
            let hit = egui::Rect::from_center_size(
                card.right_center() - egui::vec2(distance, 0.0),
                egui::Vec2::splat(36.0),
            );
            let response = ui.interact(
                hit,
                ui.id().with(label),
                if enabled {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                },
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label)
            });
            let hover = studio::motion(ui.ctx(), response.id, response.hovered() && enabled, 0.16);
            ui.painter()
                .circle_filled(hit.center(), 18.0, palette.highest.gamma_multiply(hover));
            studio::material_icon(
                ui.painter(),
                hit.center(),
                glyph,
                22.0,
                if enabled {
                    palette.muted
                } else {
                    palette.muted.gamma_multiply(0.35)
                },
            );
            if response.on_hover_text(label).clicked() && enabled {
                if is_close {
                    action.close = true;
                } else {
                    action.resync = true;
                }
            }
        }
    } else if chrome > 0.0 {
        let header = header.translate(egui::vec2(0.0, (chrome - 1.0) * 32.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(header));
        ui.set_opacity(chrome);
        ui.horizontal(|ui| {
            if has_sync {
                let label = if offset.abs() >= 0.05 {
                    format!("Sync lyrics  {offset:+.1} s")
                } else {
                    "Sync lyrics".into()
                };
                action.resync = studio::dialog_button(ui, &label, true, false)
                    .on_hover_text("Align the highlighted line with the current playback position")
                    .clicked();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                action.close = mode_button(ui, "×", "Close lyrics");
            });
        });
    }
    if action.resync {
        ui.data_mut(|data| data.insert_temp(resync_id, true));
        ui.ctx().request_repaint();
    }
    action
}

fn mode_button(ui: &mut egui::Ui, icon: &str, label: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(38.0), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let fill = if response.hovered() || response.has_focus() {
        Color32::from_white_alpha(42)
    } else {
        Color32::from_black_alpha(90)
    };
    ui.painter().circle_filled(rect.center(), 19.0, fill);
    studio::icon(ui.painter(), rect.center(), icon, Color32::WHITE);
    response.on_hover_text(label).clicked()
}

fn attribution(ui: &mut egui::Ui) {
    ui.add_space(35.0);
    ui.label(RichText::new("Lyrics provided by LRCLIB").color(Color32::from_gray(145)));
}

pub fn text_row(
    ui: &mut egui::Ui,
    line: &str,
    options: &crate::desktop_options::Options,
    color: Color32,
) {
    let size = options.text_size as f32;
    let mut job = egui::text::LayoutJob::default();
    job.append(
        line,
        0.,
        egui::TextFormat {
            font_id: egui::FontId::new(size, studio::bold_family()),
            line_height: Some(size * options.spacing as f32 / 100.),
            color,
            ..Default::default()
        },
    );
    job.halign = options.alignment;
    job.wrap.max_width = ui.available_width().max(1.);
    let galley = ui.fonts(|fonts| fonts.layout_job(job));
    let (row, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), galley.size().y.max(size)),
        egui::Sense::hover(),
    );
    let anchor = egui::pos2(
        egui::lerp(row.x_range(), options.alignment.to_factor()),
        row.top(),
    );
    ui.painter().galley(anchor, galley, color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lyric_fade_reaches_exact_targets_without_jump_when_retargeted() {
        let lit = LyricFade {
            from: 0.38,
            to: 1.0,
            started: 5.0,
        };
        assert!((lit.at(5.0) - 0.38).abs() < 1e-6);
        let middle = lit.at(5.15);
        assert!(middle > 0.38 && middle < 1.0);
        let hovered = LyricFade {
            from: middle,
            to: 0.8,
            started: 5.15,
        };
        assert!((hovered.at(5.15) - middle).abs() < 1e-6);
        assert!((hovered.at(5.45) - 0.8).abs() < 1e-6);
        assert!((lyric_spring(0.0)).abs() < 1e-6);
        assert_eq!(lyric_spring(1.0), 1.0);
    }

    #[test]
    fn lyric_follow_keeps_the_compose_anchor_visible_at_small_sizes() {
        let viewport = egui::Rect::from_min_size(egui::pos2(0.0, 74.0), egui::vec2(600.0, 500.0));
        assert_eq!(lyric_follow_delta(354.0, viewport), -100.0);
        assert_eq!(lyric_follow_delta(154.0, viewport), 100.0);
        let tiny = egui::Rect::from_min_size(viewport.min, egui::vec2(300.0, 120.0));
        let offset = lyric_follow_delta(354.0, tiny);
        assert!(tiny.y_range().contains(354.0 + offset));
    }

    #[test]
    fn repeated_lrc_timestamps_and_word_timings_survive() {
        let lines = parse_lrc(
            "[ar:Example]\n[00:08.4][00:10.60] Two\n[00:01.99]<00:01.99>One <00:02.5>word\n[00:NaN] Bad",
        );
        assert_eq!(
            lines.iter().map(|line| line.time).collect::<Vec<_>>(),
            [1.99, 8.4, 10.6]
        );
        assert_eq!(lines[0].text, "One word");
        assert_eq!(active_word(&lines[0], 2.49), Some(0));
        assert_eq!(active_word(&lines[0], 2.50), Some(1));
        assert!((sync_offset(&lines, 2.0, 0.35) + 0.01).abs() < 1e-9);
    }

    #[test]
    fn lyricsfile_words_and_fallback_lines_follow_forward_and_backward_seeks() {
        let record: LyricsResponse = serde_json::from_value(json!({
            "lyricsfile": "version: '1.0'
lines:
  - text: First word
    start_ms: 1200
    words:
      - text: 'First '
        start_ms: 1200
        end_ms: 1480
      - text: word
        start_ms: 1600
  - text: Second line
    start_ms: 2400
",
            "syncedLyrics": "[00:00.00] Ignore this fallback"
        }))
        .unwrap();
        let Lyrics::Synced(lines) = into_lyrics(record).unwrap() else {
            panic!("expected synced lyrics")
        };
        assert_eq!(active_line(&lines, 1.19), None);
        assert_eq!(active_line(&lines, 2.40), Some(1));
        assert!(lines[1].words.is_empty());
        assert_eq!(active_line(&lines, 1.61), Some(0));
        assert_eq!(active_word(&lines[0], 1.61), Some(1));
        assert_eq!(active_word(&lines[0], 1.48), None);
        assert_eq!(active_word(&lines[0], 1.47), Some(0));
        assert_eq!(active_word(&lines[0], 2.40), None);
    }

    #[test]
    #[ignore = "requires network access to LRCLIB"]
    fn live_lrclib_returns_word_sync_for_nod_krai() {
        let track = Track {
            content: Default::default(),
            id: String::new(),
            title: "Nod-Krai".into(),
            artist: "HOYO-MiX, AURORA".into(),
            album: None,
            duration_ms: Some(260_000),
            artwork: None,
        };
        let lyrics = load(&crate::catalog::client(), &track, Some(260.0)).unwrap();
        assert!(lyrics.has_words());
    }

    #[test]
    fn wallpaper_renders_and_moves_highlight_after_seek() {
        use crate::wallpaper_lyrics::{Caption, draw};
        let lines: std::sync::Arc<[Line]> = parse_lrc(
            "[00:01.00] Previous
[00:02.00]<00:02.00>First <00:03.00>second<00:04.00>
[00:04.00] Next",
        )
        .into();
        let at = |seconds| {
            let mut pixels = vec![0; 520 * 128];
            draw(
                &mut pixels,
                520,
                Some(&Caption::new(lines.clone(), seconds, [127, 199, 230])),
            );
            pixels
        };
        let before = at(2.5);
        assert!(before.iter().any(|&pixel| pixel != 0));
        assert_eq!(before[0], 0);
        assert_ne!(before, at(3.5));
        assert_ne!(before, at(4.5));
        assert_eq!(before, at(2.5));
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires a live Wayland session with layer-shell"]
    fn native_wayland_lyrics_accepts_and_replaces_caption_frames() {
        use crate::{
            visualizer::{Placement, SurfaceFrame, Wallpaper},
            wallpaper_lyrics::Caption,
        };
        let lines: std::sync::Arc<[Line]> =
            parse_lrc("[00:00.00]<00:00.00>Test <00:01.00>lyrics").into();
        let placement = Placement::Lyrics { x: 215, y: 264 };
        let mut wallpaper = Wallpaper::open(placement).unwrap();
        for time in [0.5, 1.5, 0.5] {
            let frame = SurfaceFrame::lyrics(
                placement,
                Some(Caption::new(lines.clone(), time, [127, 199, 230])),
            );
            let mut mapped = false;
            for _ in 0..20 {
                mapped |= wallpaper.tick(frame.clone()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(mapped);
        }
    }

    #[test]
    fn tolerates_null_and_rejects_wrong_edits_and_artists() {
        let track = Track {
            content: Default::default(),
            id: "dQw4w9WgXcQ".into(),
            title: "Nod-Krai".into(),
            artist: "HOYO-MiX, AURORA".into(),
            album: None,
            duration_ms: None,
            artwork: None,
        };
        let record = |artist: &str, duration: serde_json::Value, text: &str| {
            json!({
                "trackName": "Nod-Krai", "artistName": artist, "duration": duration,
                "instrumental": null, "syncedLyrics": text, "lyricsfile": {"future": "schema"}
            })
        };
        let records = vec![
            record("HOYO-MiX, AURORA", json!(null), "[00:00.00] Unknown"),
            record("Unrelated Artist", json!(260), "[00:00.00] Wrong artist"),
            record("HOYO-MiX, AURORA", json!(4), "[00:00.00] Wrong edit"),
            record("HOYO‐MiX & AURORA", json!(260), "[00:01.00] Expected"),
        ];
        let Lyrics::Synced(lines) = select_record(records, &track, Some(260.0)).unwrap() else {
            panic!("expected timed lyrics")
        };
        assert_eq!(lines[0].text, "Expected");
    }
}
