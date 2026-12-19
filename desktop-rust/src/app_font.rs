use crate::{library, studio};
use eframe::egui;
use std::{
    io::{Read, Write},
    path::Path,
    sync::mpsc,
};

type Loaded = Result<Option<(String, Vec<u8>)>, &'static str>;

#[derive(Default)]
pub struct Picker {
    pending: Option<mpsc::Receiver<Loaded>>,
    error: Option<&'static str>,
}

fn read_font(path: &Path) -> Result<Vec<u8>, &'static str> {
    const LIMIT: u64 = 32 * 1024 * 1024;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|_| "Could not read font")?;
    if bytes.len() as u64 > LIMIT {
        return Err("Font exceeds 32 MB");
    }
    let face = ab_glyph::FontRef::try_from_slice(&bytes).map_err(|_| "Invalid TTF or OTF font")?;
    if !ab_glyph::Font::height_unscaled(&face).is_finite()
        || ab_glyph::Font::height_unscaled(&face) <= 0.
    {
        return Err("Invalid font metrics");
    }
    Ok(bytes)
}

fn load(current: Option<String>) -> Loaded {
    let dir = eframe::storage_dir(library::APP_ID).ok_or("App storage unavailable")?;
    let saved = dir.join("custom-font");
    if let Some(name) = current {
        return Ok(Some((name, read_font(&saved)?)));
    }
    let Some(path) = rfd::FileDialog::new()
        .add_filter("Font", &["ttf", "otf"])
        .pick_file()
    else {
        return Ok(None);
    };
    let bytes = read_font(&path)?;
    let name = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let save = || -> std::io::Result<()> {
        std::fs::create_dir_all(&dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(&bytes)?;
        temp.persist(saved)?;
        Ok(())
    };
    save().map_err(|_| "Could not save font")?;
    Ok(Some((name, bytes)))
}

impl Picker {
    pub fn restore(ctx: &egui::Context, current: Option<String>) -> Self {
        let mut picker = Self::default();
        if current.is_some() {
            picker.start(ctx, current);
        }
        picker
    }
    fn start(&mut self, ctx: &egui::Context, current: Option<String>) {
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.error = None;
        std::thread::spawn(move || {
            let _ = tx.send(load(current));
            ctx.request_repaint();
        });
    }
    pub fn poll(&mut self, ctx: &egui::Context, name: &mut Option<String>) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => self.error = Some("Could not load font"),
            Ok(Err(error)) => self.error = Some(error),
            Ok(Ok(None)) => (),
            Ok(Ok(Some((label, bytes)))) => {
                *name = Some(label);
                studio::configure_fonts(ctx, Some(bytes));
            }
        }
        self.pending = None;
    }
    pub fn settings(&mut self, ui: &mut egui::Ui, name: &mut Option<String>) {
        studio::heading(ui, "App font", 16.);
        ui.add_enabled_ui(self.pending.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                if studio::settings_chip(ui, "System", name.is_none()) {
                    *name = None;
                    self.error = None;
                    studio::configure_fonts(ui.ctx(), None);
                }
                if let Some(label) = name.as_ref() {
                    ui.label(label);
                }
                if ui.button("Import font…").clicked() {
                    self.start(ui.ctx(), None);
                }
            });
        });
        if let Some(error) = self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
    }
}

#[test]
fn invalid_font_cannot_replace_the_active_font() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(b"invalid").unwrap();
    assert!(read_font(file.path()).is_err());
}
