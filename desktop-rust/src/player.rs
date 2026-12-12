use std::ffi::{CStr, CString, c_char, c_double, c_int, c_void};
use std::ptr::{NonNull, null};
use std::{
    cell::Cell,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

type Handle = *mut c_void;
type Command = unsafe extern "C" fn(Handle, *const *const c_char) -> c_int;
type ReadProperty = unsafe extern "C" fn(Handle, *const c_char, c_int, *mut c_void) -> c_int;
type Free = unsafe extern "C" fn(*mut c_void);
type ErrorString = unsafe extern "C" fn(c_int) -> *const c_char;
type RequestLogs = unsafe extern "C" fn(Handle, *const c_char) -> c_int;
type WaitEvent = unsafe extern "C" fn(Handle, c_double) -> *const Event;

#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *const c_void,
}

#[repr(C)]
struct EndFile {
    reason: c_int,
    error: c_int,
}

#[repr(C)]
struct LogMessage {
    prefix: *const c_char,
    level: *const c_char,
    text: *const c_char,
}

fn playback_hint(text: &str) -> Option<&'static str> {
    let text = text.to_ascii_lowercase();
    if text.contains("not a bot") || text.contains("sign in to confirm") {
        Some("YouTube requested sign-in verification.")
    } else if text.contains("not found") && (text.contains("yt-dlp") || text.contains("youtube-dl"))
    {
        Some("yt-dlp was not found.")
    } else if text.contains("403") && (text.contains("http") || text.contains("forbidden")) {
        Some("The audio server denied this stream (HTTP 403).")
    } else if text.contains("429") || text.contains("too many requests") {
        Some("The audio server rate-limited the request.")
    } else if text.contains("requested format is not available") {
        Some("No matching audio format was available.")
    } else if text.contains("timed out") || text.contains("network is unreachable") {
        Some("The audio connection timed out or was unreachable.")
    } else if text.contains("video unavailable") || text.contains("private video") {
        Some("YouTube reported that this track is unavailable.")
    } else {
        None
    }
}

#[derive(PartialEq, Eq)]
pub enum PlaybackEvent {
    Playing,
    Finished,
    Failed(String),
    Unavailable(String),
    CommandError { message: String, loading: bool },
}

type Destroy = unsafe extern "C" fn(Handle);

#[derive(Clone, Default)]
struct Snapshot {
    generation: u64,
    paused: Option<bool>,
    duration: Option<f64>,
    position: Option<f64>,
    metadata: Option<Arc<MediaMetadata>>,
}

#[derive(Default)]
pub(crate) struct MediaMetadata {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
}

#[derive(Clone)]
pub(crate) struct PositionReader {
    snapshot: Arc<Mutex<Snapshot>>,
    generation: u64,
}

impl PartialEq for PositionReader {
    fn eq(&self, other: &Self) -> bool {
        self.generation == other.generation && Arc::ptr_eq(&self.snapshot, &other.snapshot)
    }
}

impl PositionReader {
    pub fn seconds(&self) -> Option<f64> {
        let snapshot = self.snapshot.lock().ok()?;
        (snapshot.generation == self.generation)
            .then_some(snapshot.position)
            .flatten()
    }
}

struct CommandRequest {
    generation: u64,
    args: Vec<String>,
}

pub struct Player {
    requests: mpsc::SyncSender<CommandRequest>,
    events: mpsc::Receiver<(u64, PlaybackEvent)>,
    snapshot: Arc<Mutex<Snapshot>>,
    generation: Cell<u64>,
}

impl Player {
    pub fn new(ctx: eframe::egui::Context) -> Result<Self, String> {
        Self::spawn(ctx, &[])
    }

    fn spawn(
        ctx: eframe::egui::Context,
        options: &'static [(&'static std::ffi::CStr, &'static std::ffi::CStr)],
    ) -> Result<Self, String> {
        let (requests, incoming) = mpsc::sync_channel::<CommandRequest>(64);
        let (outgoing, events) = mpsc::channel();
        let snapshot = Arc::new(Mutex::new(Snapshot::default()));
        let shared = Arc::clone(&snapshot);
        std::thread::Builder::new()
            .name("metrolist-playback".into())
            .spawn(move || {
                let native = match NativePlayer::with_options(options) {
                    Ok(player) => player,
                    Err(error) => {
                        let _ = outgoing.send((0, PlaybackEvent::Unavailable(error)));
                        ctx.request_repaint();
                        return;
                    }
                };
                let mut generation = 0;
                let mut loaded = false;
                let mut metadata = None;
                loop {
                    let mut changed = false;
                    let interval = if loaded { 32 } else { 65 };
                    match incoming.recv_timeout(Duration::from_millis(interval)) {
                        Ok(request) => {
                            if generation != request.generation {
                                native.events();
                                generation = request.generation;
                                loaded = false;
                                metadata = None;
                            }
                            let args: Vec<_> = request.args.iter().map(String::as_str).collect();
                            if let Err(message) = native.command(&args) {
                                let loading = args.first() == Some(&"loadfile");
                                let _ = outgoing.send((
                                    generation,
                                    PlaybackEvent::CommandError { message, loading },
                                ));
                            }
                            changed = true;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    let events = native.events();
                    for event in &events {
                        loaded = *event == PlaybackEvent::Playing;
                        metadata = loaded.then(|| {
                            Arc::new(MediaMetadata {
                                title: native.text(c"metadata/by-key/title"),
                                artist: native.text(c"metadata/by-key/artist"),
                                album: native.text(c"metadata/by-key/album"),
                            })
                        });
                    }
                    let next = Snapshot {
                        generation,
                        paused: native.flag(c"pause"),
                        metadata: metadata.clone(),
                        duration: if loaded {
                            native.number(c"duration")
                        } else {
                            None
                        },
                        position: if loaded {
                            native.number(c"time-pos")
                        } else {
                            None
                        },
                    };
                    if let Ok(mut cached) = shared.lock() {
                        changed |= next.paused == Some(true) && cached.position != next.position;
                        *cached = next;
                    }
                    changed |= !events.is_empty();
                    for event in events {
                        let _ = outgoing.send((generation, event));
                    }
                    if changed {
                        ctx.request_repaint();
                    }
                }
            })
            .map_err(|error| format!("Could not start the playback worker: {error}"))?;
        Ok(Self {
            requests,
            events,
            snapshot,
            generation: Cell::new(0),
        })
    }

    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        let mut generation = self.generation.get();
        if matches!(args.first(), Some(&("loadfile" | "stop"))) {
            generation += 1;
        }
        self.requests
            .try_send(CommandRequest {
                generation,
                args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            })
            .map_err(|error| match error {
                mpsc::TrySendError::Full(_) => "Audio player is busy. Try again.",
                mpsc::TrySendError::Disconnected(_) => "Audio player is unavailable.",
            })?;
        self.generation.set(generation);
        Ok(())
    }

    pub fn events(&self) -> Vec<PlaybackEvent> {
        self.events
            .try_iter()
            .filter_map(|(generation, event)| {
                (generation == self.generation.get()
                    || matches!(event, PlaybackEvent::Unavailable(_)))
                .then_some(event)
            })
            .collect()
    }

    fn current_snapshot(&self) -> Option<Snapshot> {
        let snapshot = self.snapshot.lock().ok()?;
        (snapshot.generation == self.generation.get()).then(|| snapshot.clone())
    }

    pub fn metadata(&self) -> Option<Arc<MediaMetadata>> {
        self.current_snapshot()?.metadata
    }

    pub fn position_reader(&self) -> PositionReader {
        PositionReader {
            snapshot: Arc::clone(&self.snapshot),
            generation: self.generation.get(),
        }
    }

    pub fn number(&self, name: &std::ffi::CStr) -> Option<f64> {
        let snapshot = self.current_snapshot()?;
        match name.to_bytes() {
            b"duration" => snapshot.duration,
            b"time-pos" => snapshot.position,
            _ => None,
        }
    }

    pub fn flag(&self, name: &std::ffi::CStr) -> Option<bool> {
        (name == c"pause").then_some(())?;
        self.current_snapshot()?.paused
    }
}

struct NativePlayer {
    handle: NonNull<c_void>,
    command: Command,
    read_property: ReadProperty,
    free: Free,
    destroy: Destroy,
    wait_event: WaitEvent,
    error_string: ErrorString,
    hint: Cell<Option<&'static str>>,
    _library: libloading::Library,
}

impl NativePlayer {
    fn with_options(options: &[(&std::ffi::CStr, &std::ffi::CStr)]) -> Result<Self, String> {
        #[cfg(target_os = "windows")]
        let library_name = "mpv-2.dll";
        #[cfg(target_os = "macos")]
        let library_name = "libmpv.2.dylib";
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let library_name = "libmpv.so.2";

        // Function signatures and property formats come from libmpv's client.h.
        unsafe {
            let library = libloading::Library::new(library_name)
                .map_err(|_| format!("Install {library_name} to enable playback."))?;
            let create = *library
                .get::<unsafe extern "C" fn() -> Handle>(b"mpv_create")
                .map_err(|e| e.to_string())?;
            let initialize = *library
                .get::<unsafe extern "C" fn(Handle) -> c_int>(b"mpv_initialize")
                .map_err(|e| e.to_string())?;
            let set_option = *library
                .get::<unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int>(
                    b"mpv_set_option_string",
                )
                .map_err(|e| e.to_string())?;
            let command = *library
                .get::<Command>(b"mpv_command")
                .map_err(|e| e.to_string())?;
            let read_property = *library
                .get::<ReadProperty>(b"mpv_get_property")
                .map_err(|e| e.to_string())?;
            let free = *library
                .get::<Free>(b"mpv_free")
                .map_err(|error| error.to_string())?;
            let wait_event = *library
                .get::<WaitEvent>(b"mpv_wait_event")
                .map_err(|e| e.to_string())?;
            let error_string = *library
                .get::<ErrorString>(b"mpv_error_string")
                .map_err(|e| e.to_string())?;
            let request_logs = *library
                .get::<RequestLogs>(b"mpv_request_log_messages")
                .map_err(|e| e.to_string())?;
            let destroy = *library
                .get::<Destroy>(b"mpv_terminate_destroy")
                .map_err(|e| e.to_string())?;
            let handle = NonNull::new(create()).ok_or("Could not create the audio player.")?;
            let player = Self {
                handle,
                command,
                read_property,
                free,
                destroy,
                wait_event,
                error_string,
                hint: Cell::new(None),
                _library: library,
            };
            for (name, value) in [
                (c"config", c"no"),
                (c"idle", c"yes"),
                (c"vid", c"no"),
                (c"audio-display", c"no"),
                (c"ytdl", c"yes"),
                (c"ytdl-format", c"bestaudio/best"),
            ]
            .into_iter()
            .chain(options.iter().copied())
            {
                if set_option(handle.as_ptr(), name.as_ptr(), value.as_ptr()) < 0 {
                    return Err(format!(
                        "Could not set mpv option {}.",
                        name.to_string_lossy()
                    ));
                }
            }
            if initialize(handle.as_ptr()) < 0 {
                return Err("Could not initialize the audio player.".into());
            }
            request_logs(handle.as_ptr(), c"warn".as_ptr());
            Ok(player)
        }
    }

    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        if matches!(args.first(), Some(&("loadfile" | "stop"))) {
            self.hint.set(None);
        }
        let args: Vec<_> = args
            .iter()
            .map(|arg| CString::new(*arg))
            .collect::<Result<_, _>>()
            .map_err(|_| "Invalid playback argument.")?;
        let pointers: Vec<_> = args
            .iter()
            .map(|arg| arg.as_ptr())
            .chain([null()])
            .collect();
        let code = unsafe { (self.command)(self.handle.as_ptr(), pointers.as_ptr()) };
        if code < 0 {
            Err(format!(
                "Playback command failed: {}.",
                self.error_text(code)
            ))
        } else {
            Ok(())
        }
    }

    fn error_text(&self, code: c_int) -> String {
        let pointer = unsafe { (self.error_string)(code) };
        if pointer.is_null() {
            return format!("mpv error {code}");
        }
        unsafe { CStr::from_ptr(pointer) }
            .to_string_lossy()
            .into_owned()
    }

    pub fn events(&self) -> Vec<PlaybackEvent> {
        let mut events = Vec::new();
        for _ in 0..128 {
            // libmpv owns this event until the next mpv_wait_event call.
            let event = unsafe { &*(self.wait_event)(self.handle.as_ptr(), 0.0) };
            match event.id {
                0 => break,
                2 if !event.data.is_null() => {
                    let log = unsafe { &*event.data.cast::<LogMessage>() };
                    if !log.text.is_null()
                        && let Some(hint) =
                            playback_hint(&unsafe { CStr::from_ptr(log.text) }.to_string_lossy())
                    {
                        self.hint.set(Some(hint));
                    }
                }
                8 => {
                    self.hint.set(None);
                    events.push(PlaybackEvent::Playing);
                }
                7 if !event.data.is_null() => {
                    let data = unsafe { &*event.data.cast::<EndFile>() };
                    match data.reason {
                        0 => events.push(PlaybackEvent::Finished),
                        4 => events.push(PlaybackEvent::Failed(self.hint.take().map_or_else(
                            || format!("Audio failed to load: {}.", self.error_text(data.error)),
                            str::to_owned,
                        ))),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        events
    }

    fn text(&self, name: &CStr) -> Option<String> {
        let mut raw = std::ptr::null_mut::<c_char>();
        unsafe {
            if (self.read_property)(
                self.handle.as_ptr(),
                name.as_ptr(),
                1,
                (&mut raw as *mut *mut c_char).cast(),
            ) < 0
                || raw.is_null()
            {
                return None;
            }
            let text = CStr::from_ptr(raw).to_string_lossy().trim().to_owned();
            (self.free)(raw.cast());
            (!text.is_empty()).then_some(text)
        }
    }

    pub fn number(&self, name: &std::ffi::CStr) -> Option<f64> {
        let mut value: c_double = 0.0;
        let code = unsafe {
            (self.read_property)(
                self.handle.as_ptr(),
                name.as_ptr(),
                5,
                (&mut value as *mut f64).cast(),
            )
        };
        (code >= 0 && value.is_finite()).then_some(value)
    }

    pub fn flag(&self, name: &std::ffi::CStr) -> Option<bool> {
        let mut value: c_int = 0;
        let code = unsafe {
            (self.read_property)(
                self.handle.as_ptr(),
                name.as_ptr(),
                3,
                (&mut value as *mut c_int).cast(),
            )
        };
        (code >= 0).then_some(value != 0)
    }
}

impl Drop for NativePlayer {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.handle.as_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, Instant},
    };

    #[test]
    #[ignore = "requires a local libmpv installation"]
    fn reports_failed_load_for_a_missing_audio_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing.wav");
        let player = Player::spawn(eframe::egui::Context::default(), &[(c"ao", c"null")]).unwrap();
        player
            .command(&["loadfile", path.to_str().unwrap(), "replace"])
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            if let Some(PlaybackEvent::Failed(message)) = player
                .events()
                .into_iter()
                .find(|event| matches!(event, PlaybackEvent::Failed(_)))
            {
                assert!(message.starts_with("Audio failed to load:"));
                assert!(!message.contains("missing.wav"));
                break;
            }
            assert!(Instant::now() < deadline, "No failure received from libmpv");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    #[ignore = "requires a local libmpv installation"]
    fn opens_pauses_and_seeks_local_audio() {
        let path = std::env::temp_dir().join(format!("metrolist-test-{}.wav", std::process::id()));
        let frames = 5 * 8000_u32;
        let bytes = frames * 2;
        let mut wave = b"RIFF".to_vec();
        wave.extend((36 + bytes).to_le_bytes());
        wave.extend(b"WAVEfmt ");
        wave.extend(16_u32.to_le_bytes());
        wave.extend(1_u16.to_le_bytes()); // PCM
        wave.extend(1_u16.to_le_bytes()); // Mono
        wave.extend(8000_u32.to_le_bytes());
        wave.extend(16000_u32.to_le_bytes());
        wave.extend(2_u16.to_le_bytes());
        wave.extend(16_u16.to_le_bytes());
        wave.extend(b"data");
        wave.extend(bytes.to_le_bytes());
        wave.resize(wave.len() + bytes as usize, 0);
        fs::write(&path, wave).unwrap();

        let player = Player::spawn(
            eframe::egui::Context::default(),
            &[(c"ao", c"null"), (c"pause", c"yes")],
        )
        .unwrap();
        player
            .command(&["loadfile", path.to_str().unwrap(), "replace"])
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut loaded = false;
        while Instant::now() < deadline {
            if player.events().contains(&PlaybackEvent::Playing) {
                loaded = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(loaded);
        assert_eq!(player.flag(c"pause"), Some(true));
        assert_eq!(player.number(c"duration"), Some(5.0));
        player.command(&["seek", "2", "absolute+exact"]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if player
                .number(c"time-pos")
                .is_some_and(|time| (time - 2.0).abs() < 0.1)
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Playback did not seek to 2 seconds"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        player.command(&["set", "pause", "no"]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while player.flag(c"pause") != Some(false) {
            assert!(Instant::now() < deadline, "Playback did not resume");
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(player);
        fs::remove_file(path).unwrap();
    }
}
