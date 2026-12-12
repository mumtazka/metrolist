use crate::catalog::{Track, valid_id};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub const APP_ID: &str = "io.github.mumtazka.metrolist";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    #[serde(alias = "songs")]
    pub tracks: Vec<Track>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Download {
    pub track: Track,
    pub path: PathBuf,
}

#[derive(Deserialize)]
struct KotlinDownload {
    #[serde(flatten)]
    track: Track,
    #[serde(rename = "localPath")]
    path: PathBuf,
}

fn kotlin_home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

pub fn kotlin_cache() -> Vec<Download> {
    kotlin_home()
        .and_then(|home| fs::read(home.join(".cache/metrolist/index.json")).ok())
        .map(|bytes| audio_records(&bytes))
        .unwrap_or_default()
}

fn audio_records(bytes: &[u8]) -> Vec<Download> {
    serde_json::from_slice::<Vec<KotlinDownload>>(bytes)
        .unwrap_or_default()
        .into_iter()
        .filter(|record| valid_id(&record.track.id) && record.path.is_file())
        .map(|record| Download {
            track: record.track,
            path: record.path,
        })
        .collect()
}

pub fn import_kotlin() -> (Vec<Playlist>, Vec<Download>) {
    kotlin_home()
        .map(|home| {
            let path = home.join(".config/metrolist");
            let playlists = fs::read(path.join("local_playlists.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Vec<Playlist>>(&bytes).ok())
                .unwrap_or_default();
            let downloads = fs::read(path.join("downloads.json"))
                .ok()
                .map(|bytes| audio_records(&bytes))
                .unwrap_or_default();
            (playlists, downloads)
        })
        .unwrap_or_default()
}

pub fn id() -> Result<String, String> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| "Could not create a local identifier.")?;
    let mut output = String::with_capacity(32);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(output, "{byte:02x}");
    }
    Ok(output)
}

pub fn download(track: Track) -> Result<Download, String> {
    if !valid_id(&track.id) {
        return Err("Invalid YouTube track ID.".into());
    }
    let folder = eframe::storage_dir(APP_ID)
        .ok_or("Could not locate the downloads folder.")?
        .join("downloads");
    let staging = folder.join(format!(".partial-{}", id()?));
    fs::create_dir_all(&staging).map_err(|_| "Could not create the downloads folder.")?;
    let result = download_into(track, &folder, &staging, OsStr::new("yt-dlp"));
    let _ = fs::remove_dir_all(staging);
    result
}

fn download_into(
    track: Track,
    folder: &Path,
    staging: &Path,
    executable: &OsStr,
) -> Result<Download, String> {
    let audio = download_audio(&track, staging, executable, None)?;
    let target = folder
        .join(&track.id)
        .with_extension(audio.extension().ok_or("Missing audio file format.")?);
    fs::rename(audio, &target).map_err(|_| "Could not save the downloaded audio file.")?;
    Ok(Download {
        track,
        path: target,
    })
}

pub fn download_audio(
    track: &Track,
    staging: &Path,
    executable: &OsStr,
    max_bytes: Option<u64>,
) -> Result<PathBuf, String> {
    if !valid_id(&track.id) {
        return Err("Invalid YouTube track ID.".into());
    }
    let url = format!("https://www.youtube.com/watch?v={}", track.id);
    let mut command = Command::new(executable);
    if let Some(limit) = max_bytes {
        command.args(["--max-filesize", &limit.to_string()]);
    }
    command
        .args([
            "--ignore-config",
            "--no-playlist",
            "--no-progress",
            "--no-mtime",
            "--socket-timeout",
            "10",
            "--retries",
            "2",
            "--format",
            "bestaudio",
            "--output",
            "audio.%(ext)s",
            "--",
            &url,
        ])
        .current_dir(staging)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|_| "Could not start yt-dlp. Check your installation.")?;
    let deadline = Instant::now() + Duration::from_secs(if max_bytes.is_some() { 60 } else { 180 });
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Err("YouTube audio could not be downloaded.".into()),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(150)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("The download did not finish.".into());
            }
        }
    }
    let file = fs::read_dir(staging)
        .map_err(|_| "Could not read the downloaded file.")?
        .filter_map(Result::ok)
        .find(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_file())
                && entry.path().file_stem().is_some_and(|stem| stem == "audio")
                && entry.path().extension().is_some_and(|ext| {
                    ext == "webm" || ext == "m4a" || ext == "opus" || ext == "mp4"
                })
        })
        .ok_or("yt-dlp did not produce a supported audio file.")?;
    Ok(file.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn downloader_publishes_only_a_completed_audio_file() {
        use std::os::unix::fs::PermissionsExt;
        let folder =
            std::env::temp_dir().join(format!("metrolist-download-test-{}", id().unwrap()));
        let staging = folder.join("staging");
        fs::create_dir_all(&staging).unwrap();
        let helper = folder.join("downloader");
        fs::write(&helper, "#!/bin/sh\nprintf 'finished' > audio.opus\n").unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
        let track = Track {
            id: "dQw4w9WgXcQ".into(),
            title: "Example".into(),
            artist: "Example".into(),
            artwork: None,
            album: None,
            duration_ms: None,
        };
        let result = download_into(track, &folder, &staging, helper.as_os_str()).unwrap();
        assert_eq!(result.path, folder.join("dQw4w9WgXcQ.opus"));
        assert_eq!(fs::read(result.path).unwrap(), b"finished");
        assert!(!staging.join("audio.opus").exists());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn imports_existing_kotlin_audio_and_skips_missing_files() {
        let folder = std::env::temp_dir().join(format!("metrolist-library-test-{}", id().unwrap()));
        fs::create_dir(&folder).unwrap();
        let existing = folder.join("audio.opus");
        fs::write(&existing, b"test file").unwrap();
        let kotlin = serde_json::json!([
            {"id":"dQw4w9WgXcQ", "title":"Stored", "artist":"Example",
             "albumArt":"https://i.ytimg.com/test.jpg", "localPath":existing},
            {"id":"YQHsXMglC9A", "title":"Missing", "artist":"Example", "localPath":folder.join("missing.opus")}
        ]);
        let records = audio_records(&serde_json::to_vec(&kotlin).unwrap());
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].path, existing);
        assert_eq!(
            records[0].track.artwork.as_deref(),
            Some("https://i.ytimg.com/test.jpg")
        );
        fs::remove_dir_all(folder).unwrap();
    }
}
