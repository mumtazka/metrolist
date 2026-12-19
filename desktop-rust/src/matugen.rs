use crate::theme::{Palette, rgb};
use eframe::egui;
use std::{collections::HashMap, path::PathBuf, sync::mpsc, time::Duration};

#[derive(Default)]
pub struct Watcher {
    stop: Option<mpsc::Sender<()>>,
    changes: Option<mpsc::Receiver<Option<[Palette; 2]>>>,
    current: Option<[Palette; 2]>,
}

impl Watcher {
    pub fn poll(&mut self, ctx: &egui::Context, enabled: bool, dark: bool) -> Option<Palette> {
        if !enabled {
            *self = Self::default();
            return None;
        }
        let changes = self.changes.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            let (stop, cancel) = mpsc::channel();
            self.stop = Some(stop);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let path = std::env::var_os("XDG_CONFIG_HOME")
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .or_else(|| {
                        std::env::var_os("HOME")
                            .or_else(|| std::env::var_os("USERPROFILE"))
                            .map(|home| PathBuf::from(home).join(".config"))
                    });
                let Some(path) = path else { return };
                let file = path.join("metrolist/matugen.properties");
                let mut previous = None;
                loop {
                    let next = match std::fs::read_to_string(&file) {
                        Ok(text) => parse(&text).or(previous),
                        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
                        Err(_) => previous,
                    };
                    if next != previous {
                        if tx.send(next).is_err() {
                            break;
                        }
                        previous = next;
                        ctx.request_repaint();
                    }
                    if cancel.recv_timeout(Duration::from_secs(2))
                        != Err(mpsc::RecvTimeoutError::Timeout)
                    {
                        break;
                    }
                }
            });
            rx
        });
        if let Some(value) = changes.try_iter().last() {
            self.current = value;
        }
        self.current.map(|pair| pair[usize::from(dark)])
    }
}
fn parse(text: &str) -> Option<[Palette; 2]> {
    let values: HashMap<_, _> = text
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect();
    let scheme = |mode: &str| {
        let role = |name: &str| {
            let value = values
                .get(format!("{mode}.{name}").as_str())?
                .trim_start_matches('#');
            if value.len() != 6 {
                return None;
            }
            u32::from_str_radix(value, 16).ok().map(rgb)
        };
        Some(Palette {
            background: role("background")?,
            low: role("surface_container_low")?,
            container: role("surface_container")?,
            high: role("surface_container_high")?,
            highest: role("surface_container_highest")?,
            outline: role("outline")?,
            outline_variant: role("outline_variant")?,
            text: role("on_surface")?,
            muted: role("on_surface_variant")?,
            primary: role("primary")?,
            secondary: role("secondary")?,
            tertiary: role("tertiary")?,
            // Older Matugen inputs may not export container shades.
            secondary_container: role("secondary_container").or_else(|| {
                Some(role("surface_container")?.lerp_to_gamma(role("secondary")?, 0.24))
            })?,
            tertiary_container: role("tertiary_container").or_else(|| {
                Some(role("surface_container")?.lerp_to_gamma(role("tertiary")?, 0.24))
            })?,
            selected: role("primary_container")?,
            on_primary: role("on_primary")?,
            on_selected: role("on_primary_container")?,
        })
    };
    Some([scheme("light")?, scheme("dark")?])
}
