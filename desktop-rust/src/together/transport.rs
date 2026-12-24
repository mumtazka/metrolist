use super::{wire::*, *};
use std::{
    io::ErrorKind,
    net::{TcpStream, ToSocketAddrs},
    sync::mpsc,
};
use tungstenite::{Message as Frame, protocol::WebSocketConfig};

pub struct Connection {
    pub out: mpsc::SyncSender<Packet>,
    pub events: mpsc::Receiver<Result<Packet, String>>,
}
pub fn endpoint(raw: &str) -> Result<url::Url, String> {
    let url = url::Url::parse(raw.trim()).map_err(|_| "Invalid WebSocket URL")?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if (!local || url.scheme() != "ws") && url.scheme() != "wss"
        || url.host().is_none()
        || url.password().is_some()
        || !url.username().is_empty()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return Err("Use wss:// or a local ws:// server".into());
    }
    Ok(url)
}
impl Connection {
    pub fn open(ctx: egui::Context, url: url::Url) -> Self {
        let (out, rx) = mpsc::sync_channel(48);
        let (tx, events) = mpsc::sync_channel(64);
        std::thread::spawn(move || {
            if let Err(e) = run(&ctx, url, rx, &tx) {
                let _ = tx.send(Err(e));
                ctx.request_repaint();
            }
        });
        Self { out, events }
    }
}
fn run(
    ctx: &egui::Context,
    url: url::Url,
    rx: mpsc::Receiver<Packet>,
    tx: &mpsc::SyncSender<Result<Packet, String>>,
) -> Result<(), String> {
    let host = url.host_str().unwrap().trim_matches(['[', ']']);
    let tcp = (host, url.port_or_known_default().unwrap())
        .to_socket_addrs()
        .map_err(|_| "Server not found")?
        .take(4)
        .find_map(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(4)).ok())
        .ok_or("Could not connect to server")?;
    let timeout = Some(Duration::from_secs(8));
    tcp.set_write_timeout(timeout).map_err(|e| e.to_string())?;
    tcp.set_read_timeout(timeout).map_err(|e| e.to_string())?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(262144))
        .max_frame_size(Some(262144));
    let (mut ws, _) = tungstenite::client_tls_with_config(url.as_str(), tcp, Some(config), None)
        .map_err(|_| "WebSocket handshake failed")?;
    // Windows keeps timeout options on the individual socket handle. Set the
    // polling timeout on the stream that the websocket actually reads from.
    let socket = match ws.get_mut() {
        tungstenite::stream::MaybeTlsStream::Plain(socket) => socket,
        tungstenite::stream::MaybeTlsStream::Rustls(stream) => &mut stream.sock,
        _ => return Err("Unsupported room transport".into()),
    };
    socket
        .set_read_timeout(Some(Duration::from_millis(60)))
        .map_err(|e| e.to_string())?;
    let mut ping = Instant::now();
    let mut received = Instant::now();
    let mut seq = 0;
    let mut ready = false;
    let caps = Capabilities {
        protobuf: true,
        compression: true,
        version: env!("CARGO_PKG_VERSION").into(),
        features: vec!["replace_queue".into(), "origin_tag".into()],
        host: false,
    };
    ws.send(Frame::Binary(
        Packet::new("client_capabilities", caps)
            .encode_to_vec()
            .into(),
    ))
    .map_err(|e| e.to_string())?;
    loop {
        if received.elapsed() > Duration::from_secs(if ready { 50 } else { 10 }) {
            return Err("Room server timed out".into());
        }
        loop {
            let packet = match rx.try_recv() {
                Ok(packet) => packet,
                Err(mpsc::TryRecvError::Disconnected) => {
                    let _ = ws.send(Frame::Binary(
                        Packet::pair("leave_room", "", "").encode_to_vec().into(),
                    ));
                    let _ = ws.close(None);
                    return Ok(());
                }
                Err(mpsc::TryRecvError::Empty) => break,
            };
            let data = packet.encode_to_vec();
            if data.len() > 262144 {
                return Err("Room update too large".into());
            }
            ws.send(Frame::Binary(data.into()))
                .map_err(|_| "Room connection lost")?;
        }
        if ready && ping.elapsed() >= Duration::from_secs(if seq < 3 { 2 } else { 15 }) {
            seq += 1;
            ws.send(Frame::Binary(
                Packet::new(
                    "ping",
                    Ping {
                        time: now(),
                        sequence: seq,
                    },
                )
                .encode_to_vec()
                .into(),
            ))
            .map_err(|_| "Room connection lost")?;
            ping = Instant::now();
        }
        match ws.read() {
            Ok(Frame::Binary(bytes)) => {
                let packet = Packet::unpack(&bytes)?;
                if !ready && packet.kind != "server_capabilities" {
                    return Err("Incompatible Listen Together server".into());
                }
                ready = true;
                received = Instant::now();
                tx.try_send(Ok(packet))
                    .map_err(|_| "Room updates overloaded")?;
                ctx.request_repaint();
            }
            Ok(Frame::Close(_)) => return Err("Room closed".into()),
            Ok(_) => (),
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => return Err("Room connection lost".into()),
        }
    }
}
