use super::*;
use std::net::{TcpListener, TcpStream};
use tungstenite::{Message as Frame, WebSocket};
fn read(ws: &mut WebSocket<TcpStream>) -> Packet {
    let frame = ws.read().unwrap();
    Packet::unpack(&frame.into_data()).unwrap()
}
fn write(ws: &mut WebSocket<TcpStream>, packet: Packet) {
    ws.send(Frame::Binary(packet.encode_to_vec().into()))
        .unwrap();
}
fn handle(session: &mut Session, options: &Options) {
    let packet = session
        .connection
        .as_ref()
        .unwrap()
        .events
        .recv_timeout(Duration::from_secs(4))
        .unwrap()
        .unwrap();
    session.receive(packet, options).unwrap();
}
fn accept(server: &TcpListener) -> WebSocket<TcpStream> {
    let (socket, _) = server.accept().unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    let mut ws = tungstenite::accept(socket).unwrap();
    let packet = read(&mut ws);
    assert_eq!(packet.kind, "client_capabilities");
    assert!(
        Capabilities::decode(packet.body.as_slice())
            .unwrap()
            .protobuf
    );
    write(
        &mut ws,
        Packet::new(
            "server_capabilities",
            Capabilities {
                protobuf: true,
                host: true,
                ..Default::default()
            },
        ),
    );
    ws
}
#[test]
fn two_clients_approve_join_follow_and_leave() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let fixture = std::thread::spawn(move || {
        let mut host = accept(&server);
        assert_eq!(read(&mut host).kind, "create_room");
        write(
            &mut host,
            Packet::new(
                "room_created",
                Joined {
                    code: "ABCD1234".into(),
                    id: "host".into(),
                    token: "host-token".into(),
                    state: None,
                },
            ),
        );
        let mut guest = accept(&server);
        let join = read(&mut guest);
        assert_eq!(join.kind, "join_room");
        let pair = Pair::decode(join.body.as_slice()).unwrap();
        assert_eq!(pair.first, "ABCD1234");
        write(
            &mut host,
            Packet::pair("join_request", "guest", &pair.second),
        );
        assert_eq!(read(&mut host).kind, "approve_join");
        write(
            &mut guest,
            Packet::new(
                "join_approved",
                Joined {
                    code: "ABCD1234".into(),
                    id: "guest".into(),
                    token: "guest-token".into(),
                    state: Some(Room {
                        code: "ABCD1234".into(),
                        host: "host".into(),
                        ..Default::default()
                    }),
                },
            ),
        );
        let mut track = read(&mut host);
        assert_eq!(track.kind, "playback_action");
        track.kind = "sync_playback".into();
        write(&mut guest, track);
        assert_eq!(read(&mut guest).kind, "leave_room");
    });
    let ctx = egui::Context::default();
    let options = Options {
        server: format!("ws://{address}/ws"),
        name: "Tester".into(),
        ..Default::default()
    };
    let mut host = Session::default();
    host.connect(&ctx, &options, true);
    handle(&mut host, &options);
    handle(&mut host, &options);
    assert!(host.hosting());
    let mut guest = Session {
        input: "https://metrolist.cc/listen?code=abcd1234".into(),
        ..Default::default()
    };
    guest.connect(&ctx, &options, false);
    handle(&mut guest, &options);
    handle(&mut host, &options);
    assert_eq!(host.requests[0].second, "Tester");
    host.respond("approve_join", "guest");
    handle(&mut guest, &options);
    assert!(guest.guest());
    let action = Action {
        action: "change_track".into(),
        track: Some(Song {
            id: "12345678901".into(),
            title: "Example".into(),
            ..Default::default()
        }),
        position: 3200,
        revision: 9,
        ..Default::default()
    };
    host.send(Packet::new("playback_action", action));
    handle(&mut guest, &options);
    assert_eq!(guest.remote.track.as_ref().unwrap().title, "Example");
    for (rev, kind, pos) in [
        (10, "play", 3500),
        (11, "seek", 41000),
        (12, "pause", 43000),
        (8, "play", 2000),
    ] {
        guest
            .receive(
                Packet::new(
                    "sync_playback",
                    Action {
                        action: kind.into(),
                        position: pos,
                        revision: rev,
                        ..Default::default()
                    },
                ),
                &options,
            )
            .unwrap();
    }
    assert_eq!(guest.remote.position, 43000);
    assert!(!guest.remote.playing);
    guest.leave("");
    fixture.join().unwrap();
}
#[test]
fn validates_links_endpoints_and_tracks() {
    assert_eq!(
        invitation("metrolist://listen-together/abcd1234").as_deref(),
        Some("ABCD1234")
    );
    assert!(invitation("https://example.org/listen?code=12345678").is_none());
    assert!(invitation("ABCD123!").is_none());
    assert!(transport::endpoint("ws://example.org").is_err());
    assert!(transport::endpoint(DEFAULT_SERVER).is_ok());
    assert!(
        Song {
            id: "../etc".into(),
            title: "X".into(),
            ..Default::default()
        }
        .track()
        .is_none()
    );
}
#[test]
fn compressed_payload_is_bounded() {
    use std::io::Write;
    for size in [128, 2097153] {
        let mut zip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        zip.write_all(&vec![0; size]).unwrap();
        let packet = Packet {
            body: zip.finish().unwrap(),
            compressed: true,
            ..Default::default()
        };
        assert_eq!(Packet::unpack(&packet.encode_to_vec()).is_ok(), size == 128);
    }
}

#[test]
fn failed_join_keeps_input_but_discards_room_identity() {
    let mut session = Session {
        join: true,
        input: "ABCD1234".into(),
        me: "guest".into(),
        host: "host".into(),
        ..Default::default()
    };
    session.leave("Disconnected");
    assert!(session.join);
    assert_eq!(session.input, "ABCD1234");
    assert!(!session.guest() && !session.hosting());
    assert!(session.connection.is_none());
}
