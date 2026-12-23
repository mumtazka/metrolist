// Mirrors Metrolist's pinHyprlandMiniplayer (GPL-3.0), including legacy toggle verification.
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

pub fn socket() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    let instance = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    if runtime.is_empty() || instance.is_empty() {
        return None;
    }
    Some(
        PathBuf::from(runtime)
            .join("hypr")
            .join(instance)
            .join(".socket.sock"),
    )
}
#[derive(Default)]
pub struct Pin {
    session: Option<mpsc::Sender<()>>,
}
impl Pin {
    pub fn update(&mut self, open: bool, enabled: bool) {
        if !open || !enabled {
            self.session = None;
            return;
        }
        if self.session.is_some() {
            return;
        }
        let Some(path) = socket() else { return };
        let (session, cancel) = mpsc::channel();
        self.session = Some(session);
        std::thread::spawn(move || {
            pin(&path, &cancel);
        });
    }
}
fn request(path: &Path, command: &str) -> Option<String> {
    let mut stream = UnixStream::connect(path).ok()?;
    let timeout = Some(Duration::from_millis(500));
    stream.set_read_timeout(timeout).ok()?;
    stream.set_write_timeout(timeout).ok()?;
    stream.write_all(command.as_bytes()).ok()?;
    let mut response = String::new();
    stream
        .take(4 * 1024 * 1024)
        .read_to_string(&mut response)
        .ok()?;
    Some(response)
}
#[derive(serde::Deserialize)]
struct Client {
    address: String,
    mapped: bool,
    pinned: bool,
    floating: bool,
}
fn player(path: &Path) -> Option<Client> {
    let clients: Vec<serde_json::Value> =
        serde_json::from_str(&request(path, "j/clients")?).ok()?;
    let mut matching = clients
        .into_iter()
        .filter(|c| c["pid"] == std::process::id() && c["title"] == "Metrolist player");
    let client = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    serde_json::from_value(client).ok()
}
fn pin(path: &Path, cancel: &mpsc::Receiver<()>) -> Option<()> {
    let active = || matches!(cancel.try_recv(), Err(mpsc::TryRecvError::Empty));
    for _ in 0..15 {
        if !active() {
            return None;
        }
        let Some(client) = player(path).filter(|c| c.mapped) else {
            if cancel.recv_timeout(Duration::from_millis(100))
                != Err(mpsc::RecvTimeoutError::Timeout)
            {
                return None;
            }
            continue;
        };
        let address = client.address;
        let hex = address.strip_prefix("0x")?;
        if client.pinned || hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let dispatch = |command: String| {
            if !active() {
                return None;
            }
            Some(request(path, &format!("dispatch {command}"))?.trim() == "ok")
        };
        let enable = |action: &str| {
            dispatch(format!(
                r#"hl.dsp.window.{action}({{window="address:{address}", action="enable"}})"#
            ))
        };
        if !client.floating
            && !enable("float")?
            && !dispatch(format!("setfloating address:{address}"))?
        {
            return None;
        }
        if enable("pin")? {
            return Some(());
        }
        // The legacy dispatcher toggles, so re-read before and after each attempt.
        let unpinned = || {
            player(path)
                .is_some_and(|c| c.address == address && c.mapped && c.floating && !c.pinned)
        };
        if unpinned() {
            for _ in 0..2 {
                if !dispatch(format!("pin address:{address}"))? || !unpinned() {
                    break;
                }
            }
        }
        return Some(());
    }
    None
}

#[test]
fn pin_uses_explicit_enable_for_our_player_only() {
    use std::os::unix::net::UnixListener;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fake.sock");
    let socket = UnixListener::bind(&path).unwrap();
    socket.set_nonblocking(true).unwrap();
    let (_keep_alive, cancel) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let end = std::time::Instant::now() + Duration::from_secs(3);
        let mut commands = Vec::new();
        while std::time::Instant::now() < end && commands.len() < 3 {
            let Ok((mut stream, _)) = socket.accept() else {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            let mut bytes = [0; 256];
            let len = stream.read(&mut bytes).unwrap();
            let command = String::from_utf8(bytes[..len].to_vec()).unwrap();
            if command == "j/clients" {
                let client = |pid: u32, address: &str| serde_json::json!({"title":"Metrolist player","pid":pid,"mapped":true,"floating":false,"pinned":false,"address":address});
                let reply =
                    serde_json::json!([client(0, "0xb"), client(std::process::id(), "0xa")]);
                stream.write_all(reply.to_string().as_bytes()).unwrap();
            } else {
                stream.write_all(b"ok").unwrap();
            }
            commands.push(command);
        }
        commands
    });
    assert_eq!(pin(&path, &cancel), Some(()));
    assert_eq!(
        server.join().unwrap(),
        [
            "j/clients",
            r#"dispatch hl.dsp.window.float({window="address:0xa", action="enable"})"#,
            r#"dispatch hl.dsp.window.pin({window="address:0xa", action="enable"})"#
        ]
    );
}
