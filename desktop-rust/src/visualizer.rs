use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread::JoinHandle,
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
pub(crate) mod wayland;
#[cfg(target_os = "linux")]
pub(crate) use wayland::Wallpaper;
#[cfg(windows)]
pub(crate) mod windows;
#[cfg(windows)]
pub(crate) use windows::Wallpaper;
#[cfg(not(any(target_os = "linux", windows)))]
mod unsupported {
    use super::{DragUpdate, Placement, SurfaceFrame};
    pub struct Wallpaper;
    impl Wallpaper {
        pub fn open(_: Placement) -> Result<Self, String> {
            Err("Wallpaper visualizer is available on Wayland and Windows.".into())
        }
        pub fn take_drag(&mut self) -> Option<DragUpdate> {
            None
        }
        pub fn tick(&mut self, _: SurfaceFrame) -> Result<bool, String> {
            Ok(false)
        }
    }
}
#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) use unsupported::Wallpaper;

const BANDS: usize = 50;
const FRAME_TIME: Duration = Duration::from_millis(16);
type Levels = [u16; BANDS];

#[derive(Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub wave: bool,
    pub height: u16,
    pub width: u16,
    pub spacing: u16,
    pub rounding: u16,
    pub opacity: u8,
    pub hide_fullscreen: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            wave: false,
            height: 320,
            width: 17,
            spacing: 3,
            rounding: 0,
            opacity: 100,
            hide_fullscreen: false,
        }
    }
}

impl Settings {
    pub fn normalize(&mut self) {
        self.height = self.height.clamp(40, 480);
        self.width = self.width.clamp(3, 50);
        self.spacing = self.spacing.min(12);
        self.rounding = self.rounding.min(12);
        self.opacity = self.opacity.min(100);
    }

    #[cfg(target_os = "linux")]
    pub fn import_end4(&mut self) -> Result<(), String> {
        use serde_json::Value;
        let file = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config"))
            })
            .ok_or("Config directory unavailable.")?
            .join("illogical-impulse/config.json");
        let bytes = std::fs::read(file).map_err(|_| "Could not read End-4 config.json.")?;
        let data: Value =
            serde_json::from_slice(&bytes).map_err(|_| "Invalid End-4 config.json.")?;
        let config = data
            .pointer("/background/widgets/visualizer")
            .and_then(Value::as_object)
            .ok_or("No wallpaper visualizer settings found.")?;
        let number = |name: &str, previous: u16| {
            config
                .get(name)
                .and_then(Value::as_f64)
                .map_or(previous, |value| value.round() as u16)
        };
        self.height = number("height", self.height);
        self.width = number("targetBarWidth", self.width);
        self.spacing = number("barSpacing", self.spacing);
        self.rounding = number("barRounding", self.rounding);
        if let Some(opacity) = config.get("opacity").and_then(Value::as_f64) {
            self.opacity = (opacity * 100.0).round() as u8;
        }
        if let Some(mode) = config.get("mode").and_then(Value::as_str) {
            self.wave = matches!(mode, "wave" | "waves");
        }
        if let Some(hide) = config.get("hideWhenFullscreen").and_then(Value::as_bool) {
            self.hide_fullscreen = hide;
        }
        self.normalize();
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Frame {
    settings: Settings,
    color: [u8; 3],
    levels: Levels,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Placement {
    Bottom(u16),
    Lyrics { x: i32, y: i32 },
}

impl Placement {
    fn size(self) -> (u32, u32) {
        match self {
            Self::Bottom(height) => (0, u32::from(height)),
            Self::Lyrics { .. } => (520, 128),
        }
    }
}

#[derive(Default)]
pub(crate) struct DragUpdate {
    pub dx: i32,
    pub dy: i32,
    pub finished: bool,
}

#[derive(Clone, PartialEq)]
pub(crate) struct SurfaceFrame {
    pub placement: Placement,
    content: SurfaceContent,
}

#[derive(Clone, PartialEq)]
enum SurfaceContent {
    Spectrum(Frame),
    Lyrics(Option<crate::wallpaper_lyrics::Caption>),
}

impl SurfaceFrame {
    pub fn lyrics(placement: Placement, caption: Option<crate::wallpaper_lyrics::Caption>) -> Self {
        Self {
            placement,
            content: SurfaceContent::Lyrics(caption),
        }
    }

    fn accepts_input(&self) -> bool {
        matches!(self.content, SurfaceContent::Lyrics(Some(_)))
    }

    fn draw(&self, pixels: &mut [u32], width: usize, height: usize) {
        match &self.content {
            SurfaceContent::Spectrum(frame) => draw(pixels, width, height, *frame),
            SurfaceContent::Lyrics(caption) => {
                crate::wallpaper_lyrics::draw(pixels, width, caption.as_ref())
            }
        }
    }
}

#[derive(Default)]
pub struct Visualizer {
    worker: Option<Worker>,
    stopping: Vec<JoinHandle<()>>,
    input: Option<(Settings, [u8; 3])>,
    pub status: Option<String>,
}

struct Worker {
    input: Arc<Mutex<(Settings, [u8; 3])>>,
    updates: mpsc::Receiver<Result<(), String>>,
    thread: JoinHandle<()>,
}

impl Visualizer {
    pub fn update(
        &mut self,
        ctx: &eframe::egui::Context,
        settings: Settings,
        color: [u8; 3],
        fullscreen: bool,
    ) {
        self.stopping.retain(|thread| !thread.is_finished());
        let desired = (settings.enabled && !(settings.hide_fullscreen && fullscreen))
            .then_some((settings, color));
        if let Some(worker) = &self.worker {
            while let Ok(update) = worker.updates.try_recv() {
                self.status = Some(
                    update
                        .err()
                        .unwrap_or_else(|| "CAVA is running on the wallpaper.".into()),
                );
            }
        }
        if self.input == desired {
            return;
        }
        self.input = desired;
        match (desired, &self.worker) {
            (Some(next), Some(worker)) => {
                if let Ok(mut input) = worker.input.lock() {
                    *input = next;
                }
            }
            (Some(next), None) => {
                self.status = Some("Starting CAVA…".into());
                self.worker = Some(Worker::start(ctx.clone(), next));
            }
            _ => {
                self.worker = None;
                self.status = settings
                    .enabled
                    .then(|| "Hidden while Metrolist is fullscreen.".into());
            }
        }
    }
    fn stop(&mut self) {
        if let Some(Worker { thread, .. }) = self.worker.take() {
            self.stopping.push(thread);
        }
    }
}

impl Drop for Visualizer {
    fn drop(&mut self) {
        self.stop();
        for thread in self.stopping.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Worker {
    fn start(ctx: eframe::egui::Context, input: (Settings, [u8; 3])) -> Self {
        let input = Arc::new(Mutex::new(input));
        let state = Arc::downgrade(&input);
        let (send, updates) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let run = || -> Result<(), String> {
                let height = state
                    .upgrade()
                    .ok_or("CAVA stopped.")?
                    .lock()
                    .map_err(|_| "CAVA state unavailable.")?
                    .0
                    .height;
                let mut wallpaper = Wallpaper::open(Placement::Bottom(height))?;
                let mut cava = Cava::start()?;
                let mut ready = false;
                let mut waiting_reported = false;
                while let Some(input) = state.upgrade() {
                    let (settings, color) = *input.lock().map_err(|_| "CAVA state unavailable.")?;
                    drop(input);
                    if cava
                        .child
                        .try_wait()
                        .map_err(|_| "CAVA status unavailable.")?
                        .is_some()
                    {
                        return Err(
                            "CAVA stopped. Check the default audio output and CAVA installation."
                                .into(),
                        );
                    }
                    let sample = cava.sample.lock().ok().and_then(|sample| *sample);
                    let levels = sample
                        .filter(|(_, received)| received.elapsed() < Duration::from_millis(300))
                        .map_or([0; BANDS], |(levels, _)| levels);
                    let frame = Frame {
                        settings,
                        color,
                        levels,
                    };
                    if wallpaper.tick(SurfaceFrame {
                        placement: Placement::Bottom(settings.height),
                        content: SurfaceContent::Spectrum(frame),
                    })? && !ready
                        && sample.is_some()
                    {
                        ready = true;
                        let _ = send.send(Ok(()));
                        ctx.request_repaint();
                    }
                    if sample.is_none()
                        && cava.started.elapsed() > Duration::from_secs(6)
                        && !waiting_reported
                    {
                        waiting_reported = true;
                        let _ = send.send(Err(
                            "Waiting for CAVA audio. Play something on your default output.".into(),
                        ));
                        ctx.request_repaint();
                    }
                    std::thread::sleep(FRAME_TIME);
                }
                Ok(())
            };
            if let Err(error) = run() {
                let _ = send.send(Err(error));
                ctx.request_repaint();
            }
        });
        Self {
            input,
            updates,
            thread,
        }
    }
}

struct Cava {
    child: Child,
    _config: tempfile::NamedTempFile,
    sample: Arc<Mutex<Option<(Levels, Instant)>>>,
    started: Instant,
}

impl Cava {
    fn start() -> Result<Self, String> {
        let mut config =
            tempfile::NamedTempFile::new().map_err(|_| "Could not create CAVA configuration.")?;
        config.write_all(b"[general]\nmode = waves\nframerate = 60\nautosens = 1\nbars = 50\nsleep_timer = 3\n\n[output]\nmethod = raw\nraw_target = /dev/stdout\ndata_format = ascii\nascii_max_range = 1000\nchannels = mono\nmono_option = average\n\n[smoothing]\nnoise_reduction = 20\n")
            .map_err(|_| "Could not write CAVA configuration.")?;
        let mut command = Command::new(if cfg!(windows) { "cava.exe" } else { "cava" });
        command
            .arg("-p")
            .arg(config.path())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command.spawn().map_err(|error| {
            format!("Could not start CAVA. Install it and add it to PATH. ({error})")
        })?;
        let stdout = child.stdout.take().expect("piped CAVA output");
        let sample = Arc::new(Mutex::new(None));
        let output = Arc::clone(&sample);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(levels) = parse_levels(&line)
                    && let Ok(mut current) = output.lock()
                {
                    *current = Some((levels, Instant::now()));
                }
            }
        });
        Ok(Self {
            child,
            _config: config,
            sample,
            started: Instant::now(),
        })
    }
}

impl Drop for Cava {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn parse_levels(line: &str) -> Option<Levels> {
    let mut fields = line.trim().trim_end_matches(';').split(';');
    let mut levels = [0; BANDS];
    for level in &mut levels {
        *level = fields.next()?.trim().parse::<u16>().ok()?.min(1000);
    }
    fields.next().is_none().then_some(levels)
}

fn draw(pixels: &mut [u32], width: usize, height: usize, frame: Frame) {
    pixels.fill(0);
    if width < 2
        || height == 0
        || frame.settings.opacity == 0
        || frame.levels.iter().all(|&v| v == 0)
    {
        return;
    }
    let color = |opacity: u8| {
        let [r, g, b] = frame.color.map(|v| u32::from(v) * u32::from(opacity) / 255);
        u32::from(opacity) << 24 | r << 16 | g << 8 | b
    };
    let alpha = (u16::from(frame.settings.opacity) * 255 / 100) as u8;
    let gap = usize::from(frame.settings.spacing);
    let count = (width / (usize::from(frame.settings.width) + gap)).max(2);
    let raw = |index: usize| {
        let band = (index as f32 / (count - 1) as f32 - 0.5).abs() * 2.0 * (BANDS - 1) as f32;
        let low = band.floor() as usize;
        let high = band.ceil() as usize;
        f32::from(frame.levels[low])
            + (f32::from(frame.levels[high]) - f32::from(frame.levels[low])) * band.fract()
    };
    let heights: Vec<_> = (0..count)
        .map(|i| {
            height as f32
                * 0.001
                * (raw(i) * 0.753
                    + (raw(i.saturating_sub(1)) + raw((i + 1).min(count - 1))) * 0.1235)
        })
        .collect();
    let solid = color(alpha);
    if frame.settings.wave {
        let fill = color(alpha / 2);
        for x in 0..width {
            let i = x as f32 / (width - 1) as f32 * (count - 1) as f32;
            let mix = i.fract();
            let smooth = mix * mix * (3.0 - 2.0 * mix);
            let value = heights[i.floor() as usize]
                + (heights[i.ceil() as usize] - heights[i.floor() as usize]) * smooth;
            let top = height.saturating_sub(value.round() as usize);
            for y in top..height {
                pixels[y * width + x] = if y < top + 3 { solid } else { fill };
            }
        }
    } else {
        let step = (width + gap) as f32 / count as f32;
        for (i, amplitude) in heights.into_iter().enumerate() {
            let left = (i as f32 * step).round() as usize;
            let right = (((i + 1) as f32 * step).round() as usize)
                .saturating_sub(gap)
                .min(width);
            let bar_height = (amplitude.round() as usize).min(height);
            let top = height - bar_height;
            let radius = usize::from(frame.settings.rounding)
                .min(right.saturating_sub(left) / 2)
                .min(bar_height / 2);
            for row in top..height {
                let edge = (row - top).min(height - 1 - row);
                let inset = if edge < radius {
                    let r = radius as f32;
                    let dy = r - edge as f32 - 0.5;
                    (r - (r * r - dy * dy).sqrt()).round() as usize
                } else {
                    0
                };
                if left + inset < right.saturating_sub(inset) {
                    pixels[row * width + left + inset..row * width + right - inset].fill(solid);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_mono_frame_and_draws_transparent_bottom_aligned_bars() {
        assert!(parse_levels("1;2;3;").is_none());
        let levels = parse_levels(&"500;".repeat(BANDS)).unwrap();
        let mut pixels = vec![0; 200 * 100];
        draw(
            &mut pixels,
            200,
            100,
            Frame {
                settings: Settings::default(),
                color: [80, 190, 255],
                levels,
            },
        );
        assert!(pixels[..200].iter().all(|&pixel| pixel == 0));
        assert_eq!(pixels[19_800], 0xff50beff);
        assert!(pixels[19_800..].contains(&0));
    }
}
