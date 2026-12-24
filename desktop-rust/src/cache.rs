use crate::{
    catalog::{Track, valid_id},
    library::{self, Download},
};
use std::{
    ffi::OsStr,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const LIMITS_MIB: [u16; 5] = [0, 50, 100, 200, 500];
pub const DEFAULT_LIMIT_MIB: u16 = 100;
const MIB: u64 = 1024 * 1024;
const MAX_TRACK_BYTES: u64 = 32 * MIB;

fn root() -> Option<PathBuf> {
    eframe::storage_dir(library::APP_ID).map(|base| base.join("stream-cache"))
}

/// Uses the same audio-only download path as manual offline downloads.
pub fn remember(track: Track, limit_mib: u16) -> io::Result<()> {
    let root = root().ok_or_else(|| io::Error::other("Missing cache directory"))?;
    remember_in(&root, &track, limit_mib, OsStr::new("yt-dlp"))
}

fn remember_in(root: &Path, track: &Track, limit_mib: u16, downloader: &OsStr) -> io::Result<()> {
    if !valid_id(&track.id) || limit_mib == 0 {
        return Err(io::Error::other("This track is not eligible for caching"));
    }
    let target = root.join(&track.id);
    if read_entry(&target).is_some() {
        return Ok(());
    }
    let limit = MAX_TRACK_BYTES.min(u64::from(limit_mib) * MIB);
    let staging = root.join(format!(
        ".partial-{}",
        library::id().map_err(io::Error::other)?
    ));
    fs::create_dir_all(&staging)?;
    let result = (|| {
        let source = library::download_audio(track, &staging, downloader, Some(limit))
            .map_err(io::Error::other)?;
        let length = source.metadata()?.len();
        if length == 0 || length > limit {
            return Err(io::Error::other("Unexpected audio length"));
        }
        fs::rename(source, staging.join("audio"))?;
        fs::write(staging.join("track.json"), serde_json::to_vec(track)?)?;
        fs::rename(&staging, target)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

struct Entry {
    download: Download,
    published: SystemTime,
    size: u64,
}

fn read_entry(folder: &Path) -> Option<Entry> {
    let id = folder.file_name()?.to_str()?;
    if !valid_id(id) || !fs::symlink_metadata(folder).ok()?.is_dir() {
        return None;
    }
    let path = folder.join("audio");
    let metadata = fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() == 0 {
        return None;
    }
    let entry_metadata = folder.join("track.json");
    let record = fs::File::open(&entry_metadata).ok()?;
    let track: Track = serde_json::from_reader(record.take(16_384)).ok()?;
    if track.id != id {
        return None;
    }
    Some(Entry {
        download: Download { track, path },
        published: metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        size: metadata.len(),
    })
}

/// Evicts only Rust-owned cache entries. Never touches Kotlin audio or manual downloads.
pub fn entries(limit_mib: u16, protected: Option<&str>) -> Vec<Download> {
    let Some(root) = root() else {
        return Vec::new();
    };
    let Ok(list) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut entries: Vec<_> = list
        .filter_map(Result::ok)
        .filter_map(|entry| read_entry(&entry.path()))
        .collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.published));
    let mut total: u64 = entries.iter().map(|entry| entry.size).sum();
    let max_bytes = u64::from(limit_mib) * MIB;
    let mut remaining = Vec::new();
    for entry in entries.into_iter().rev() {
        if total > max_bytes
            && protected != Some(entry.download.track.id.as_str())
            && let Some(folder) = entry.download.path.parent()
            && fs::remove_dir_all(folder).is_ok()
        {
            total -= entry.size;
        } else {
            remaining.push(entry.download);
        }
    }
    remaining.reverse();
    remaining
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn incomplete_media_is_never_published() {
        let root =
            std::env::temp_dir().join(format!("metrolist-cache-test-{}", library::id().unwrap()));
        fs::create_dir(&root).unwrap();
        let track = Track {
            content: Default::default(),
            id: "dQw4w9WgXcQ".into(),
            title: "Example".into(),
            artist: "Example".into(),
            artwork: None,
            album: None,
            duration_ms: None,
        };
        let downloader = root.join("downloader");
        fs::write(
            &downloader,
            "#!/bin/sh\nprintf 'partial' > audio.opus.part\n",
        )
        .unwrap();
        fs::set_permissions(&downloader, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(remember_in(&root, &track, 50, downloader.as_os_str()).is_err());
        assert!(!root.join(&track.id).exists());
        fs::write(&downloader, "#!/bin/sh\nprintf 'abcd' > audio.opus\n").unwrap();
        remember_in(&root, &track, 50, downloader.as_os_str()).unwrap();
        let entry = read_entry(&root.join(&track.id)).unwrap();
        assert_eq!(entry.size, 4);
        assert_eq!(entry.download.track, track);
        fs::remove_dir_all(root).unwrap();
    }
}
