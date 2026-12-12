use crate::{
    lyrics::{Line, active_line, active_word},
    player::PositionReader,
    visualizer::{Placement, SurfaceFrame, Wallpaper},
};
use ab_glyph::{Font, FontRef, GlyphId, ScaleFont, VariableFont, point};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const FONT: &[u8] = include_bytes!("../assets/lyrics/BricolageGrotesque.ttf");

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub x: i32,
    pub y: i32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            x: 215,
            y: 264,
        }
    }
}

impl Settings {
    #[cfg(target_os = "linux")]
    pub fn import_end4(&mut self) -> Result<(), String> {
        let config = end4_config().ok_or("Could not read the End-4 configuration.")?;
        let widget = config
            .pointer("/background/widgets/lyrics")
            .ok_or("No lyrics settings in End-4.")?;
        for (axis, coordinate) in [("x", &mut self.x), ("y", &mut self.y)] {
            if let Some(value) = widget.get(axis).and_then(serde_json::Value::as_f64) {
                *coordinate = value.round().clamp(0.0, 16000.0) as i32;
            }
        }
        if let Some(enabled) = widget.get("enable").and_then(serde_json::Value::as_bool) {
            self.enabled = enabled;
        }
        Ok(())
    }
}

#[derive(Clone)]
pub(crate) struct Cue {
    lines: Arc<[Line]>,
    clock: PositionReader,
    offset: f64,
    accent: [u8; 3],
}

impl PartialEq for Cue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.lines, &other.lines)
            && self.clock == other.clock
            && self.offset == other.offset
            && self.accent == other.accent
    }
}

impl Cue {
    pub fn new(lines: Arc<[Line]>, clock: PositionReader, offset: f64, accent: [u8; 3]) -> Self {
        Self {
            lines,
            clock,
            offset,
            accent,
        }
    }

    fn caption(&self) -> Option<Caption> {
        Some(Caption::new(
            Arc::clone(&self.lines),
            self.clock.seconds()? + self.offset,
            self.accent,
        ))
    }
}

#[derive(Clone)]
pub(crate) struct Caption {
    lines: Arc<[Line]>,
    index: Option<usize>,
    active: Option<usize>,
    sung: usize,
    accent: [u8; 3],
    light: bool,
}

impl PartialEq for Caption {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.lines, &other.lines)
            && (self.index, self.active, self.sung, self.accent, self.light)
                == (
                    other.index,
                    other.active,
                    other.sung,
                    other.accent,
                    other.light,
                )
    }
}

impl Caption {
    pub fn new(lines: Arc<[Line]>, time: f64, accent: [u8; 3]) -> Self {
        let index = active_line(&lines, time);
        let line = index.and_then(|i| lines.get(i));
        let active = line.and_then(|line| active_word(line, time));
        let sung = line.map_or(0, |line| {
            line.words.partition_point(|word| word.start <= time)
        });
        Self {
            lines,
            index,
            active,
            sung,
            accent,
            light: false,
        }
    }
}

#[derive(Default)]
pub struct Widget {
    worker: Option<Worker>,
    stopping: Vec<JoinHandle<()>>,
    pub status: Option<String>,
}

#[derive(Clone, PartialEq)]
struct Request {
    placement: Placement,
    cue: Option<Cue>,
    screen: (u32, u32),
}

struct Worker {
    request: Arc<Mutex<Option<Request>>>,
    reports: mpsc::Receiver<Report>,
    thread: JoinHandle<()>,
}

enum Report {
    Ready,
    Position(i32, i32),
    Error(String),
}

fn placement_at(x: i32, y: i32, screen: (u32, u32)) -> Placement {
    Placement::Lyrics {
        x: x.clamp(0, (screen.0 as i32 - 520).max(0)),
        y: y.clamp(0, (screen.1 as i32 - 128).max(0)),
    }
}

impl Widget {
    pub fn update(
        &mut self,
        ctx: &eframe::egui::Context,
        settings: &mut Settings,
        cue: Option<Cue>,
    ) {
        self.stopping.retain(|thread| !thread.is_finished());
        if !settings.enabled {
            self.stop();
            self.status = None;
            return;
        }
        let monitor = ctx
            .input(|input| input.viewport().monitor_size)
            .unwrap_or(eframe::egui::vec2(1920.0, 1080.0));
        if let Some(worker) = &self.worker {
            for report in worker.reports.try_iter() {
                match report {
                    Report::Ready => self.status = None,
                    Report::Position(x, y) => {
                        settings.x = x;
                        settings.y = y;
                    }
                    Report::Error(error) => self.status = Some(error),
                }
            }
        }
        let screen = (monitor.x as u32, monitor.y as u32);
        let request = Request {
            placement: placement_at(settings.x, settings.y, screen),
            cue,
            screen,
        };
        let worker = self
            .worker
            .get_or_insert_with(|| Worker::start(ctx.clone(), request.clone()));
        if let Ok(mut current) = worker.request.lock()
            && current.as_ref() != Some(&request)
        {
            *current = Some(request);
        }
    }

    fn stop(&mut self) {
        if let Some(worker) = self.worker.take() {
            if let Ok(mut request) = worker.request.lock() {
                *request = None;
            }
            self.stopping.push(worker.thread);
        }
    }
}

impl Drop for Widget {
    fn drop(&mut self) {
        self.stop();
        for thread in self.stopping.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Worker {
    fn start(ctx: eframe::egui::Context, initial: Request) -> Self {
        let placement = initial.placement;
        let request = Arc::new(Mutex::new(Some(initial)));
        let shared = Arc::clone(&request);
        let (send, reports) = mpsc::channel();
        let thread = thread::spawn(move || {
            let run = || -> Result<(), String> {
                let mut surface = Wallpaper::open(placement)?;
                let mut contrast = Contrast::default();
                let mut ready = false;
                let mut last_request = placement;
                let mut placement = placement;
                loop {
                    let Some(request) = shared.lock().ok().and_then(|request| request.clone())
                    else {
                        return Ok(());
                    };
                    if last_request != request.placement {
                        last_request = request.placement;
                        placement = last_request;
                    }
                    let mut caption = request.cue.as_ref().and_then(Cue::caption);
                    if let Some(caption) = &mut caption {
                        caption.light = contrast.is_light(placement, request.screen);
                    }
                    if surface.tick(SurfaceFrame::lyrics(placement, caption))? && !ready {
                        ready = true;
                        let _ = send.send(Report::Ready);
                        ctx.request_repaint();
                    }
                    if let Some(drag) = surface.take_drag()
                        && let Placement::Lyrics { x, y } = placement
                    {
                        placement = placement_at(
                            x.saturating_add(drag.dx),
                            y.saturating_add(drag.dy),
                            request.screen,
                        );
                        if drag.finished
                            && let Placement::Lyrics { x, y } = placement
                        {
                            let _ = send.send(Report::Position(x, y));
                            ctx.request_repaint();
                        }
                    }
                    thread::sleep(Duration::from_millis(32));
                }
            };
            if let Err(error) = run() {
                let _ = send.send(Report::Error(error));
                ctx.request_repaint();
            }
        });
        Self {
            request,
            reports,
            thread,
        }
    }
}

#[derive(Default)]
struct Contrast {
    checked: Option<Instant>,
    source: Option<(PathBuf, Option<std::time::SystemTime>)>,
    image: Option<image::GrayImage>,
    sampled: Option<(Placement, (u32, u32), bool)>,
}

impl Contrast {
    fn is_light(&mut self, placement: Placement, screen: (u32, u32)) -> bool {
        if self
            .checked
            .is_none_or(|time| time.elapsed() >= Duration::from_secs(2))
        {
            self.checked = Some(Instant::now());
            let path = wallpaper_path().map(|path| {
                let modified = std::fs::metadata(&path)
                    .and_then(|info| info.modified())
                    .ok();
                (path, modified)
            });
            if self.source != path {
                self.image = path.as_ref().and_then(|(path, _)| {
                    let mut reader = image::ImageReader::open(path)
                        .ok()?
                        .with_guessed_format()
                        .ok()?;
                    let mut limits = image::Limits::default();
                    limits.max_image_width = Some(16384);
                    limits.max_image_height = Some(16384);
                    limits.max_alloc = Some(128 * 1024 * 1024);
                    reader.limits(limits);
                    Some(reader.decode().ok()?.thumbnail(640, 640).into_luma8())
                });
                self.source = path;
                self.sampled = None;
            }
        }
        if let Some((old_placement, old_screen, light)) = self.sampled
            && (old_placement, old_screen) == (placement, screen)
        {
            return light;
        }
        let light = self.image.as_ref().is_some_and(|image| {
            let Placement::Lyrics { x, y } = placement else {
                return false;
            };
            let (sw, sh) = (screen.0.max(1) as f32, screen.1.max(1) as f32);
            let (iw, ih) = (image.width() as f32, image.height() as f32);
            let scale = (sw / iw).max(sh / ih);
            let mut bright = 0;
            for row in 0..8 {
                for col in 0..24 {
                    let sx = x as f32 + (col as f32 + 0.5) * 520.0 / 24.0;
                    let sy = y as f32 + (row as f32 + 0.5) * 128.0 / 8.0;
                    let ix = ((sx - sw / 2.0) / scale + iw / 2.0).clamp(0.0, iw - 1.0);
                    let iy = ((sy - sh / 2.0) / scale + ih / 2.0).clamp(0.0, ih - 1.0);
                    bright += u32::from(image.get_pixel(ix as u32, iy as u32)[0] >= 135);
                }
            }
            bright >= 164
        });
        self.sampled = Some((placement, screen, light));
        light
    }
}

#[cfg(target_os = "linux")]
fn end4_config() -> Option<serde_json::Value> {
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    serde_json::from_slice(&std::fs::read(dir.join("illogical-impulse/config.json")).ok()?).ok()
}

#[cfg(target_os = "linux")]
fn wallpaper_path() -> Option<PathBuf> {
    let config = end4_config()?;
    let path = config.pointer("/background/wallpaperPath")?.as_str()?;
    (!path.is_empty()).then(|| PathBuf::from(path))
}

#[cfg(windows)]
fn wallpaper_path() -> Option<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETDESKWALLPAPER, SystemParametersInfoW,
    };
    let mut path = [0_u16; 260];
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            path.len() as u32,
            path.as_mut_ptr().cast(),
            0,
        )
    };
    let end = path.iter().position(|&character| character == 0)?;
    (ok != 0 && end != 0).then(|| PathBuf::from(OsString::from_wide(&path[..end])))
}

#[cfg(not(any(target_os = "linux", windows)))]
fn wallpaper_path() -> Option<PathBuf> {
    None
}

struct Ink {
    foreground: [u8; 3],
    shadow: [u8; 3],
    glowing: bool,
    opacity: f32,
}

pub(crate) fn draw(pixels: &mut [u32], width: usize, caption: Option<&Caption>) {
    pixels.fill(0);
    let Some(caption) = caption else { return };
    static FONTS: OnceLock<(FontRef<'static>, FontRef<'static>)> = OnceLock::new();
    let (medium, bold) = FONTS.get_or_init(|| {
        let mut medium = FontRef::try_from_slice(FONT).expect("bundled Bricolage Grotesque");
        let mut bold = medium.clone();
        medium.set_variation(b"wght", 500.0);
        bold.set_variation(b"wght", 700.0);
        (medium, bold)
    });
    let context = if caption.light {
        [30, 43, 36]
    } else {
        [240, 244, 241]
    };
    let active = if caption.light {
        [16, 26, 20]
    } else {
        [255, 250, 240]
    };
    let shadow = if caption.light { [255; 3] } else { [0; 3] };
    use palette::{FromColor, Hsl, Srgb};
    let source =
        Srgb::new(caption.accent[0], caption.accent[1], caption.accent[2]).into_format::<f32>();
    let mut hsl = Hsl::from_color(source);
    hsl.lightness = if caption.light {
        0.24
    } else {
        hsl.lightness.max(0.73)
    };
    let accent: Srgb<u8> = Srgb::from_color(hsl).into_format();
    let accent = [accent.red, accent.green, accent.blue];
    let context_ink = Ink {
        foreground: context,
        shadow,
        glowing: false,
        opacity: 0.82,
    };
    let accent_ink = Ink {
        foreground: accent,
        shadow,
        glowing: false,
        opacity: 1.0,
    };
    let active_ink = Ink {
        foreground: active,
        shadow: accent,
        glowing: true,
        opacity: 1.0,
    };
    let count = caption.lines.len();
    let next = caption.index.map_or(0, |i| i + 1);
    let previous = caption.index.and_then(|i| i.checked_sub(1));
    let mut canvas = Canvas { pixels, width };
    for (index, baseline, opacity) in [
        (previous, 24.0, 0.68),
        ((next < count).then_some(next), 118.0, 0.82),
    ] {
        if let Some(index) = index {
            let line = &caption.lines[index];
            let ink = Ink {
                opacity,
                ..context_ink
            };
            canvas.text(medium, 21.0, baseline, 1, [(line.text.as_str(), &ink)]);
        }
    }
    if let Some(line) = caption.index.and_then(|i| caption.lines.get(i)) {
        if line.words.is_empty() {
            let text = if line.text.is_empty() {
                "♪"
            } else {
                &line.text
            };
            canvas.text(bold, 29.0, 66.0, 2, [(text, &accent_ink)]);
        } else {
            canvas.text(
                bold,
                29.0,
                66.0,
                2,
                line.words.iter().enumerate().map(|(i, word)| {
                    let ink = if caption.active == Some(i) {
                        &active_ink
                    } else if i < caption.sung {
                        &accent_ink
                    } else {
                        &context_ink
                    };
                    (word.text.as_str(), ink)
                }),
            );
        }
    }
}

struct Canvas<'a> {
    pixels: &'a mut [u32],
    width: usize,
}

impl Canvas<'_> {
    fn text<'a>(
        &mut self,
        font: &FontRef<'_>,
        size: f32,
        y: f32,
        max_rows: usize,
        runs: impl IntoIterator<Item = (&'a str, &'a Ink)>,
    ) {
        let scaled =
            font.as_scaled(size * font.height_unscaled() / font.units_per_em().unwrap_or(1000.0));
        let letters: Vec<_> = runs
            .into_iter()
            .flat_map(|(text, ink)| text.chars().map(move |character| (character, ink)))
            .collect();
        if letters.is_empty() {
            return;
        }

        let mut start = 0;
        let mut rows = Vec::with_capacity(max_rows);
        for row in 0..max_rows {
            let mut glyphs = Vec::new();
            let mut width = 0.0;
            let mut previous: Option<GlyphId> = None;
            let mut last_space = None;
            for (index, &(character, ink)) in letters.iter().enumerate().skip(start) {
                let glyph = scaled.glyph_id(character);
                let kern = previous.map_or(0.0, |last| scaled.kern(last, glyph));
                let advance = scaled.h_advance(glyph);
                if width + kern + advance > self.width.saturating_sub(28) as f32
                    && !glyphs.is_empty()
                {
                    if row + 1 == max_rows {
                        let ellipsis = scaled.glyph_id('…');
                        glyphs.push((ellipsis, ink, width));
                        width += scaled.h_advance(ellipsis);
                        start = letters.len();
                    } else if let Some((space, before)) = last_space {
                        glyphs.truncate(space);
                        start += space + 1;
                        width = before;
                    } else {
                        start = index;
                    }
                    break;
                }
                if character.is_whitespace() && index > start {
                    last_space = Some((glyphs.len(), width));
                }
                width += kern;
                glyphs.push((glyph, ink, width));
                width += advance;
                previous = Some(glyph);
                if index + 1 == letters.len() {
                    start = letters.len();
                }
            }
            rows.push((glyphs, width));
            if start >= letters.len() {
                break;
            }
        }
        let line_height = size * 1.08;
        let base = y - (rows.len().saturating_sub(1)) as f32 * line_height / 2.0;
        for (row, (glyphs, width)) in rows.into_iter().enumerate() {
            let left = (self.width as f32 - width) / 2.0;
            let baseline = base + row as f32 * line_height;
            for (glyph, ink, x) in glyphs {
                if let Some(outline) = font.outline_glyph(
                    glyph.with_scale_and_position(scaled.scale(), point(left + x, baseline)),
                ) {
                    self.glyph(&outline, ink);
                }
            }
        }
    }

    fn glyph(&mut self, glyph: &ab_glyph::OutlinedGlyph, ink: &Ink) {
        let bounds = glyph.px_bounds();
        let origin = (bounds.min.x as i32, bounds.min.y as i32);
        glyph.draw(|x, y, alpha| {
            let (x, y) = (origin.0 + x as i32, origin.1 + y as i32);
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                self.blend(x + dx, y + dy, ink.shadow, alpha * 0.55 * ink.opacity);
            }
            if ink.glowing {
                for (dx, dy) in [
                    (-3, 0),
                    (3, 0),
                    (0, -3),
                    (0, 3),
                    (-2, -2),
                    (2, 2),
                    (-2, 2),
                    (2, -2),
                ] {
                    self.blend(x + dx, y + dy, ink.shadow, alpha * 0.13);
                }
            }
        });
        glyph.draw(|x, y, alpha| {
            self.blend(
                origin.0 + x as i32,
                origin.1 + y as i32,
                ink.foreground,
                alpha * ink.opacity,
            );
        });
    }

    fn blend(&mut self, x: i32, y: i32, color: [u8; 3], coverage: f32) {
        if x < 0 || y < 0 || x as usize >= self.width {
            return;
        }
        let Some(pixel) = self.pixels.get_mut(y as usize * self.width + x as usize) else {
            return;
        };
        let opacity = (coverage.clamp(0.0, 1.0) * 255.0).round() as u32;
        let inverse = 255 - opacity;
        let [a, r, g, b] = pixel.to_be_bytes();
        let channel =
            |source, dest| ((u32::from(source) * opacity + u32::from(dest) * inverse) / 255) as u8;
        *pixel = u32::from_be_bytes([
            (opacity + u32::from(a) * inverse / 255) as u8,
            channel(color[0], r),
            channel(color[1], g),
            channel(color[2], b),
        ]);
    }
}

pub fn position_preview(ui: &mut eframe::egui::Ui, settings: &mut Settings) {
    use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Stroke, StrokeKind, vec2};
    let screen = ui
        .input(|input| input.viewport().monitor_size)
        .unwrap_or(vec2(1920.0, 1080.0))
        .max(vec2(520.0, 128.0));
    let scale = ui.available_width().clamp(1.0, 280.0) / screen.x;
    let limits = screen - vec2(520.0, 128.0);
    ui.label("Drag to position on wallpaper");
    let (rect, response) = ui.allocate_exact_size(screen * scale, Sense::click_and_drag());
    if (response.clicked() || response.dragged())
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let top_left =
            ((pointer - rect.min) / scale - vec2(260.0, 64.0)).clamp(egui::Vec2::ZERO, limits);
        settings.x = top_left.x.round() as i32;
        settings.y = top_left.y.round() as i32;
    }
    let position = vec2(settings.x as f32, settings.y as f32).clamp(egui::Vec2::ZERO, limits);
    let caption = Rect::from_min_size(rect.min + position * scale, vec2(520.0, 128.0) * scale);
    let paint = ui.painter_at(rect);
    paint.rect_filled(rect, 8.0, Color32::from_gray(22));
    paint.rect_stroke(
        rect,
        8.0,
        Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
        StrokeKind::Inside,
    );
    paint.rect_filled(caption, 3.0, ui.visuals().selection.bg_fill);
    paint.text(
        caption.center(),
        Align2::CENTER_CENTER,
        "♫",
        FontId::proportional(12.0),
        ui.visuals().text_color(),
    );
}
