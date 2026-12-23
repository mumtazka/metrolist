// Material Icons vector artwork: Copyright Google LLC and Android Open Source
// Project contributors. Licensed under Apache-2.0 (see LICENSE-APACHE).
// See README.md for the exact Compose dependency and rasterization details.

use base64::Engine;
use eframe::egui::{self, Color32, Pos2, Vec2};
use std::io::Read;

const TILE: usize = 48;
const COLS: usize = 8;
const ROWS: usize = 8;
const WIDTH: usize = COLS * TILE;
const HEIGHT: usize = ROWS * TILE;
const GLYPHS: &[&str] = &[
    "AccountCircle",
    "Add",
    "Album",
    "ArrowBack",
    "ArrowForward",
    "ArrowLeft",
    "ArrowRight",
    "Cached",
    "Check",
    "Close",
    "CloudDownload",
    "Delete",
    "Download",
    "DownloadDone",
    "DragHandle",
    "Edit",
    "Favorite",
    "FavoriteBorder",
    "Fullscreen",
    "GridView",
    "Headphones",
    "History",
    "HistoryOutlined",
    "Home",
    "HomeOutlined",
    "Info",
    "LibraryMusic",
    "LibraryMusicOutlined",
    "List",
    "Login",
    "Lyrics",
    "Menu",
    "Mic",
    "MoreHoriz",
    "MoreVert",
    "MusicNote",
    "Pause",
    "Person",
    "PlayArrow",
    "PlaylistAdd",
    "QueueMusic",
    "Refresh",
    "Repeat",
    "RepeatOne",
    "Search",
    "SearchOff",
    "Settings",
    "SettingsOutlined",
    "Share",
    "Shuffle",
    "SkipNext",
    "SkipPrevious",
    "Statistics",
    "StatisticsOutlined",
    "Together",
    "TogetherOutlined",
    "VolumeDown",
    "VolumeMute",
    "VolumeUp",
];

fn decode_atlas() -> Option<Vec<u8>> {
    let encoded: Vec<u8> = include_bytes!("alpha.base64")
        .iter()
        .copied()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    let packed = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    let mut pixels = Vec::with_capacity(WIDTH * HEIGHT);
    flate2::read::ZlibDecoder::new(packed.as_slice())
        .take((WIDTH * HEIGHT + 1) as u64)
        .read_to_end(&mut pixels)
        .ok()?;
    (pixels.len() == WIDTH * HEIGHT).then_some(pixels)
}

fn texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let key = egui::Id::new("metrolist-upstream-symbols-8cc5002");
    if let Some(texture) = ctx.data(|data| data.get_temp(key)) {
        return Some(texture);
    }
    let pixels = decode_atlas()?
        .into_iter()
        .map(Color32::from_white_alpha)
        .collect();
    let texture = ctx.load_texture(
        "Metrolist Material Symbols",
        egui::ColorImage::new([WIDTH, HEIGHT], pixels),
        egui::TextureOptions::LINEAR,
    );
    ctx.data_mut(|data| data.insert_temp(key, texture.clone()));
    Some(texture)
}

/// Paint the exact 24 × 24 viewBox at the requested logical viewport size.
/// Compose's auto-mirrored variants use their LTR shapes, matching this desktop UI.
pub fn paint(painter: &egui::Painter, center: Pos2, name: &str, size: f32, tint: Color32) -> bool {
    paint_transformed(painter, center, name, size, tint, Vec2::splat(1.0), 0.0)
}

pub fn paint_transformed(
    painter: &egui::Painter,
    center: Pos2,
    name: &str,
    size: f32,
    tint: Color32,
    scale: Vec2,
    angle: f32,
) -> bool {
    let Ok(index) = GLYPHS.binary_search(&name) else {
        return false;
    };
    if !painter.is_visible() {
        return true;
    }
    let Some(texture) = texture(painter.ctx()) else {
        return false;
    };
    let region = Vec2::new((index % COLS) as f32, (index / COLS) as f32);
    let atlas = Vec2::new(COLS as f32, ROWS as f32);
    let rotation = egui::emath::Rot2::from_angle(angle);
    let mut mesh = egui::Mesh::with_texture(texture.id());
    for (x, y) in [(0., 0.), (1., 0.), (1., 1.), (0., 1.)] {
        let offset = Vec2::new(x, y);
        let uv = (region + offset) / atlas;
        mesh.vertices.push(egui::epaint::Vertex {
            pos: center + rotation * ((offset - Vec2::splat(0.5)) * size * scale),
            uv: egui::pos2(uv.x, uv.y),
            color: tint,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
    true
}

#[test]
fn exact_atlas_is_complete_and_every_glyph_has_transparency() {
    assert!(GLYPHS.windows(2).all(|pair| pair[0] < pair[1]));
    let pixels = decode_atlas().unwrap();
    for (index, name) in GLYPHS.iter().enumerate() {
        let x = (index % COLS) * TILE;
        let y = (index / COLS) * TILE;
        let mut occupied = 0;
        let mut painted = 0;
        for row in pixels.chunks_exact(WIDTH).skip(y).take(TILE) {
            for &alpha in &row[x..x + TILE] {
                occupied += usize::from(alpha > 0);
                painted += usize::from(alpha == 255);
            }
        }
        assert!(painted > 0 && occupied < TILE * TILE, "{name}");
    }
}
