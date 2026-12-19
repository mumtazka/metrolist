use crate::{
    Desktop, Preferences,
    catalog::{Track, valid_id},
    desktop_options::Listen,
    library::{Playlist, PlaylistCover},
    studio,
};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashSet, VecDeque},
    io::{Read, Write},
    path::Path,
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
const LIMIT: u64 = 64 * 1024 * 1024;
#[derive(Serialize, Deserialize)]
struct Archive {
    metrolist_rust: u8,
    liked: Vec<Track>,
    playlists: Vec<Playlist>,
    history: VecDeque<Listen>,
}
impl Archive {
    fn capture(p: &Preferences) -> Self {
        Self {
            metrolist_rust: 1,
            liked: p.liked.clone(),
            playlists: p.local_playlists.clone(),
            history: p.listens.clone(),
        }
    }
    fn validate(&self) -> Result<(), String> {
        if self.metrolist_rust != 1 || self.history.len() > 2000 {
            return Err("Unsupported library backup".into());
        }
        let mut ids = HashSet::new();
        for list in &self.playlists {
            if list.name.trim().is_empty() || list.id.is_empty() || !ids.insert(&list.id) {
                return Err("Invalid playlist in backup".into());
            }
            if let Some(PlaylistCover::Image { data, .. }) = &list.cover
                && PlaylistCover::pixels(data).is_none()
            {
                return Err("Invalid cover in backup".into());
            }
        }
        if self
            .liked
            .iter()
            .chain(self.playlists.iter().flat_map(|p| &p.tracks))
            .chain(self.history.iter().map(|l| &l.track))
            .any(|t| !valid_id(&t.id))
        {
            return Err("Invalid track in backup".into());
        }
        Ok(())
    }
    fn read(path: &Path) -> Result<Self, String> {
        let mut data = Vec::new();
        std::fs::File::open(path)
            .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut data))
            .map_err(|e| e.to_string())?;
        if data.len() as u64 > LIMIT {
            return Err("Backup exceeds 64 MB".into());
        }
        let library: Self =
            serde_json::from_slice(&data).map_err(|_| "Not a Metrolist Rust library backup")?;
        library.validate()?;
        Ok(library)
    }
    fn write(&self, path: &Path) -> Result<(), String> {
        self.validate()?;
        let mut temp =
            tempfile::NamedTempFile::new_in(path.parent().ok_or("No destination folder")?)
                .map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut temp, self).map_err(|e| e.to_string())?;
        temp.flush().map_err(|e| e.to_string())?;
        if temp.as_file().metadata().map_err(|e| e.to_string())?.len() > LIMIT {
            return Err("Backup exceeds 64 MB".into());
        }
        temp.as_file().sync_all().map_err(|e| e.to_string())?;
        temp.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    days: u8,
    last: u64,
}
enum Output {
    Cancelled,
    Saved(bool),
    Preview(Archive),
}
#[derive(Default)]
pub struct Backup {
    pending: Option<mpsc::Receiver<Result<Output, String>>>,
    preview: Option<Archive>,
    status: String,
    retry: u64,
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn automatic() -> Result<std::path::PathBuf, String> {
    let base = eframe::storage_dir(crate::library::APP_ID).ok_or("Storage unavailable")?;
    std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    Ok(base.join("automatic-library.json"))
}
impl Backup {
    pub fn confirming(&self) -> bool {
        self.preview.is_some()
    }
    fn start(&mut self, ctx: &egui::Context, save: Option<Archive>, auto: bool) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.status.clear();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let run = || {
                let path = if auto {
                    automatic()?
                } else {
                    let dialog =
                        rfd::FileDialog::new().add_filter("Metrolist Rust library", &["json"]);
                    let Some(path) = (if save.is_some() {
                        dialog.set_file_name("Metrolist-library.json").save_file()
                    } else {
                        dialog.pick_file()
                    }) else {
                        return Ok(Output::Cancelled);
                    };
                    path
                };
                if let Some(archive) = save {
                    archive.write(&path)?;
                    Ok(Output::Saved(auto))
                } else {
                    Ok(Output::Preview(Archive::read(&path)?))
                }
            };
            let _ = tx.send(run());
            ctx.request_repaint();
        });
    }
}
impl Desktop {
    pub fn update_backup(&mut self, ctx: &egui::Context) {
        let b = &mut self.backup;
        let p = &mut self.preferences;
        if let Some(rx) = &b.pending {
            let result = match rx.try_recv() {
                Ok(value) => value,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => Err("Backup worker stopped".into()),
            };
            b.pending = None;
            match result {
                Ok(Output::Cancelled) => (),
                Ok(Output::Saved(auto)) => {
                    if auto {
                        p.schedule.last = now();
                    }
                    b.status = "Library backup saved".into();
                }
                Ok(Output::Preview(data)) => b.preview = Some(data),
                Err(error) => b.status = error,
            }
        }
        if let Some(data) = &b.preview {
            let mut restore = false;
            let mut cancel = false;
            let modal=egui::Modal::new(egui::Id::new("confirm-restore")).show(ctx,|ui|{
                ui.set_max_width(400.);
                studio::heading(ui,"Restore library?",22.);
                ui.label(format!("Replace your library with {} liked songs, {} playlists and {} listening events? This cannot be undone.",data.liked.len(),data.playlists.len(),data.history.len()));
                ui.horizontal(|ui|{
                    cancel=ui.button("Cancel").clicked();
                    restore=ui.button("Replace library").clicked();
                });
            });
            if restore && let Some(data) = b.preview.take() {
                p.liked = data.liked;
                p.local_playlists = data.playlists;
                p.listens = data.history;
                self.playlist_artwork = Default::default();
                b.status = "Library restored".into();
            } else if cancel || modal.should_close() {
                b.preview = None;
            }
            return;
        }
        if p.schedule.days > 0 {
            let due = p
                .schedule
                .last
                .saturating_add(86400 * u64::from(p.schedule.days))
                .max(b.retry);
            if now() >= due {
                b.retry = now() + 3600;
                b.start(ctx, Some(Archive::capture(p)), true);
            } else {
                ctx.request_repaint_after(Duration::from_secs(due.saturating_sub(now())));
            }
        }
    }
    pub fn backup_settings(&mut self, ui: &mut egui::Ui) {
        let b = &mut self.backup;
        let p = &mut self.preferences;
        studio::eyebrow(ui, "BACKUP AND RESTORE");
        studio::settings_card(ui, 0, 2, |ui| {
            studio::heading(ui, "Library backup", 16.);
            ui.label("Liked songs, playlists, covers and listening history. Rust JSON format only. No login tokens or audio files.");
            ui.add_enabled_ui(b.pending.is_none(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    if studio::settings_chip(ui, "Create backup", false) {
                        b.start(ui.ctx(), Some(Archive::capture(p)), false);
                    }
                    if studio::settings_chip(ui, "Restore from file", false) {
                        b.start(ui.ctx(), None, false);
                    }
                });
            });
            if b.pending.is_some() {
                ui.spinner();
            } else if !b.status.is_empty() {
                ui.label(&b.status);
            }
        });
        studio::settings_card(ui, 1, 2, |ui| {
            studio::heading(ui, "Automatic backup", 16.);
            ui.label("Keep the latest copy in local app storage while Metrolist runs.");
            ui.horizontal_wrapped(|ui| {
                for (label, days) in [("Off", 0), ("Daily", 1), ("Weekly", 7), ("Monthly", 30)] {
                    if studio::settings_chip(ui, label, p.schedule.days == days) {
                        p.schedule.days = days;
                        ui.ctx().request_repaint();
                    }
                }
            });
            if p.schedule.last > 0
                && b.pending.is_none()
                && ui.button("Restore latest automatic backup").clicked()
            {
                b.start(ui.ctx(), None, true);
            }
        });
        ui.add_space(16.);
    }
}
#[test]
fn invalid_archive_never_replaces_good_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("backup.json");
    let mut a = Archive::capture(&Preferences::default());
    a.write(&path).unwrap();
    a.metrolist_rust = 255;
    assert!(a.write(&path).is_err());
    assert_eq!(Archive::read(&path).unwrap().metrolist_rust, 1);
}
