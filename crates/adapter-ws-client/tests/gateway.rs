//! The gateway against a scripted server on a real socket.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers outside #[test] fns; a panic is the failure report"
)]

use adapter_ws_client::{ConnectError, Timing, WsGateway};
use app::client::ports::{GatewayError, RejectReason, Rejection, ServerEvent, SessionGateway};
use domain::chat::{ChatMessage, ChatSeq, ChatText};
use domain::ids::{MemberId, RoomCode};
use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
use domain::member::{DisplayName, Member};
use domain::playback::{PlaybackIntent, PlaybackState};
use domain::room::{ActiveMedia, Revision};
use domain::time::{LocalInstant, Millis, ServerInstant};
use domain::view::{RoomUpdate, RoomViewParts};
use futures_util::{SinkExt, StreamExt};
use protocol::{
    ActiveMediaDto, ChatMessageDto, ClientMessage, ErrorCode, MediaItemDto, MemberDto, PlaybackDto,
    RoomSnapshot, ServerMessage,
};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

type Server = WebSocketStream<TcpStream>;
const WAIT: Duration = Duration::from_secs(5);

async fn accept(listener: TcpListener) -> Server {
    let (stream, _) = timeout(WAIT, listener.accept()).await.unwrap().unwrap();
    tokio_tungstenite::accept_async(stream).await.unwrap()
}

async fn recv(server: &mut Server) -> ClientMessage {
    let frame = timeout(WAIT, server.next())
        .await
        .expect("timed out")
        .expect("stream ended")
        .expect("read error");
    match frame {
        Message::Text(text) => serde_json::from_str(text.as_str()).unwrap(),
        other => panic!("unexpected frame {other:?}"),
    }
}

async fn send(server: &mut Server, message: &ServerMessage) {
    send_text(server, &serde_json::to_string(message).unwrap()).await;
}

async fn send_text(server: &mut Server, text: &str) {
    server.send(Message::Text(text.into())).await.unwrap();
}

async fn handshake(listener: TcpListener) -> Server {
    let mut server = accept(listener).await;
    assert_eq!(
        recv(&mut server).await,
        ClientMessage::Hello {
            protocol_version: 1,
            passphrase: None
        }
    );
    send(
        &mut server,
        &ServerMessage::Welcome {
            protocol_version: 1,
        },
    )
    .await;
    server
}

async fn bind() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws", listener.local_addr().unwrap());
    (listener, url)
}

async fn connected() -> (WsGateway, mpsc::Receiver<ServerEvent>, Server) {
    let (listener, url) = bind().await;
    let (client, server) = tokio::join!(WsGateway::connect(&url, None), handshake(listener));
    let (gateway, events) = client.unwrap();
    (gateway, events, server)
}

async fn next_event(events: &mut mpsc::Receiver<ServerEvent>) -> Option<ServerEvent> {
    timeout(WAIT, events.recv()).await.expect("timed out")
}

fn film_dto() -> MediaItemDto {
    MediaItemDto {
        fingerprint: "film".into(),
        title: "Film".into(),
        duration_ms: 5_400_000,
    }
}

fn film() -> MediaItem {
    MediaItem::new(
        MediaFingerprint::parse("film").unwrap(),
        MediaTitle::parse("Film").unwrap(),
        Millis(5_400_000),
    )
    .unwrap()
}

fn name(s: &str) -> DisplayName {
    DisplayName::parse(s).unwrap()
}

fn member_dto(id: u64, name: &str) -> MemberDto {
    MemberDto {
        id,
        display_name: name.into(),
    }
}

fn code() -> RoomCode {
    RoomCode::parse("K7Q2XM").unwrap()
}

fn snapshot(
    revision: u64,
    members: Vec<MemberDto>,
    active: Option<ActiveMediaDto>,
) -> RoomSnapshot {
    RoomSnapshot {
        code: "K7Q2XM".into(),
        host: 1,
        revision,
        members,
        disconnected: vec![],
        media: vec![film_dto()],
        active,
        chat: vec![],
    }
}

fn film_paused_at_0() -> ActiveMediaDto {
    ActiveMediaDto {
        fingerprint: "film".into(),
        playback: PlaybackDto::Paused { at_ms: 0 },
    }
}

/// Joins as Bo (member 2) with the server replying `snapshot`.
async fn joined(snapshot_revision: u64) -> (WsGateway, mpsc::Receiver<ServerEvent>, Server) {
    let (gateway, events, mut server) = connected().await;
    let join = gateway.join_room(code(), name("Bo"));
    let script = async {
        assert!(matches!(
            recv(&mut server).await,
            ClientMessage::JoinRoom { request_id: 1, .. }
        ));
        send(
            &mut server,
            &ServerMessage::RoomJoined {
                request_id: 1,
                member_id: 2,
                reconnect_token: "token-2".into(),
                room: snapshot(
                    snapshot_revision,
                    vec![member_dto(1, "Ana"), member_dto(2, "Bo")],
                    Some(film_paused_at_0()),
                ),
            },
        )
        .await;
    };
    let (result, ()) = tokio::join!(join, script);
    result.unwrap();
    (gateway, events, server)
}

#[tokio::test]
async fn connect_says_hello_and_waits_for_welcome() {
    let (_gateway, _events, _server) = connected().await;
}

#[tokio::test]
async fn refused_hello_is_a_connect_error() {
    let (listener, url) = bind().await;
    let script = async {
        let mut server = accept(listener).await;
        recv(&mut server).await;
        send(
            &mut server,
            &ServerMessage::Error {
                request_id: None,
                code: ErrorCode::UnsupportedVersion,
                message: "use v1".into(),
            },
        )
        .await;
        server
    };
    let (result, _server) = tokio::join!(WsGateway::connect(&url, None), script);
    match result {
        Err(ConnectError::Refused(m)) => assert_eq!(m, "use v1"),
        Err(other) => panic!("unexpected error {other:?}"),
        Ok(_) => panic!("connect should fail"),
    }
}

#[tokio::test]
async fn connect_sends_the_passphrase() {
    let (listener, url) = bind().await;
    let script = async {
        let mut server = accept(listener).await;
        assert_eq!(
            recv(&mut server).await,
            ClientMessage::Hello {
                protocol_version: 1,
                passphrase: Some("correct horse".into())
            }
        );
        send(
            &mut server,
            &ServerMessage::Welcome {
                protocol_version: 1,
            },
        )
        .await;
        server
    };
    let (result, _server) = tokio::join!(WsGateway::connect(&url, Some("correct horse")), script);
    assert!(result.is_ok());
}

#[tokio::test]
async fn a_wrong_passphrase_is_its_own_connect_error() {
    let (listener, url) = bind().await;
    let script = async {
        let mut server = accept(listener).await;
        recv(&mut server).await;
        send(
            &mut server,
            &ServerMessage::Error {
                request_id: None,
                code: ErrorCode::WrongPassphrase,
                message: "wrong or missing passphrase".into(),
            },
        )
        .await;
        server
    };
    let (result, _server) = tokio::join!(WsGateway::connect(&url, None), script);
    match result {
        Err(ConnectError::WrongPassphrase) => {}
        Err(other) => panic!("unexpected error {other:?}"),
        Ok(_) => panic!("connect should fail"),
    }
}

fn empty_snapshot() -> RoomSnapshot {
    RoomSnapshot {
        media: vec![],
        ..snapshot(0, vec![member_dto(1, "Ana")], None)
    }
}

/// Creates a room as Ana (member 1) with the server replying an empty
/// snapshot at revision 0. The next request id is 2.
async fn created() -> (WsGateway, mpsc::Receiver<ServerEvent>, Server) {
    let (gateway, events, mut server) = connected().await;
    let create = gateway.create_room(name("Ana"));
    let script = async {
        assert!(matches!(
            recv(&mut server).await,
            ClientMessage::CreateRoom { request_id: 1, .. }
        ));
        send(
            &mut server,
            &ServerMessage::RoomCreated {
                request_id: 1,
                member_id: 1,
                reconnect_token: "token-1".into(),
                room: empty_snapshot(),
            },
        )
        .await;
    };
    let (result, ()) = tokio::join!(create, script);
    result.unwrap();
    (gateway, events, server)
}

#[tokio::test]
async fn create_room_returns_the_snapshot() {
    let (gateway, mut events, mut server) = connected().await;
    let create = gateway.create_room(name("Ana"));
    let script = async {
        assert_eq!(
            recv(&mut server).await,
            ClientMessage::CreateRoom {
                request_id: 1,
                display_name: "Ana".into(),
            }
        );
        send(
            &mut server,
            &ServerMessage::RoomCreated {
                request_id: 1,
                member_id: 1,
                reconnect_token: "token-1".into(),
                room: empty_snapshot(),
            },
        )
        .await;
    };
    let (result, ()) = tokio::join!(create, script);
    assert_eq!(
        result.unwrap(),
        RoomViewParts {
            code: code(),
            me: MemberId(1),
            host: MemberId(1),
            revision: Revision(0),
            members: vec![Member {
                id: MemberId(1),
                name: name("Ana")
            }],
            disconnected: vec![],
            media: vec![],
            active: None,
            chat: vec![],
        }
    );
    assert_eq!(events.try_recv(), Err(mpsc::error::TryRecvError::Empty));
}

#[tokio::test]
async fn an_added_item_can_become_active() {
    let (gateway, mut events, mut server) = created().await;
    gateway.add_media(film()).await.unwrap();
    assert_eq!(
        recv(&mut server).await,
        ClientMessage::AddMedia {
            request_id: 2,
            item: film_dto(),
        }
    );
    send(
        &mut server,
        &ServerMessage::Accepted {
            request_id: 2,
            revision: 1,
        },
    )
    .await;
    send(
        &mut server,
        &ServerMessage::MediaAdded {
            revision: 1,
            item: film_dto(),
        },
    )
    .await;
    send(
        &mut server,
        &ServerMessage::PlaybackChanged {
            revision: 2,
            active: Some(film_paused_at_0()),
        },
    )
    .await;
    assert_eq!(
        next_event(&mut events).await,
        Some(ServerEvent::Accepted {
            revision: Revision(1)
        })
    );
    assert_eq!(
        next_event(&mut events).await,
        Some(ServerEvent::Update(RoomUpdate::MediaAdded {
            item: film(),
            revision: Revision(1),
        }))
    );
    // Without the adapter's list growing, this would be a violation.
    assert_eq!(
        next_event(&mut events).await,
        Some(ServerEvent::Update(RoomUpdate::PlaybackChanged {
            active: Some(ActiveMedia::new(
                film().fingerprint().clone(),
                PlaybackState::paused(Millis(0), Millis(5_400_000)).unwrap(),
            )),
            revision: Revision(2),
        }))
    );
}

#[tokio::test]
async fn refused_join_is_a_gateway_error() {
    let (gateway, _events, mut server) = connected().await;
    let join = gateway.join_room(code(), name("Bo"));
    let script = async {
        assert!(matches!(
            recv(&mut server).await,
            ClientMessage::JoinRoom { request_id: 1, .. }
        ));
        send(
            &mut server,
            &ServerMessage::Error {
                request_id: Some(1),
                code: ErrorCode::RoomNotFound,
                message: "no such room".into(),
            },
        )
        .await;
    };
    let (result, ()) = tokio::join!(join, script);
    assert_eq!(
        result.unwrap_err(),
        GatewayError::Rejected(Rejection {
            reason: RejectReason::RoomNotFound,
            message: "no such room".into(),
        })
    );
}

fn server_script() -> [ServerMessage; 6] {
    [
        ServerMessage::Accepted {
            request_id: 2,
            revision: 3,
        },
        ServerMessage::PlaybackChanged {
            revision: 3,
            active: Some(ActiveMediaDto {
                fingerprint: "film".into(),
                playback: PlaybackDto::Playing {
                    from_ms: 0,
                    since_server_ms: 50_000,
                },
            }),
        },
        ServerMessage::Error {
            request_id: Some(3),
            code: ErrorCode::NotHost,
            message: "host only".into(),
        },
        ServerMessage::TimePong {
            request_id: 4,
            client_sent_ms: 1_000,
            server_ms: 50_120,
        },
        ServerMessage::MemberJoined {
            revision: 4,
            member: member_dto(3, "Cy"),
        },
        ServerMessage::MemberLeft {
            revision: 5,
            member_id: 1,
            host: 2,
        },
    ]
}

fn expected_events() -> [ServerEvent; 6] {
    [
        ServerEvent::Accepted {
            revision: Revision(3),
        },
        ServerEvent::Update(RoomUpdate::PlaybackChanged {
            active: Some(ActiveMedia::new(
                MediaFingerprint::parse("film").unwrap(),
                PlaybackState::playing(Millis(0), ServerInstant(50_000), Millis(5_400_000))
                    .unwrap(),
            )),
            revision: Revision(3),
        }),
        ServerEvent::Rejected(Rejection {
            reason: RejectReason::NotHost,
            message: "host only".into(),
        }),
        ServerEvent::Pong {
            sent: LocalInstant(1_000),
            server: ServerInstant(50_120),
        },
        ServerEvent::Update(RoomUpdate::MemberJoined {
            member: Member {
                id: MemberId(3),
                name: name("Cy"),
            },
            revision: Revision(4),
        }),
        ServerEvent::Update(RoomUpdate::MemberLeft {
            member: MemberId(1),
            host: MemberId(2),
            revision: Revision(5),
        }),
    ]
}

#[tokio::test]
async fn requests_and_replies_keep_wire_order() {
    let (gateway, mut events, mut server) = joined(2).await;
    gateway.send_intent(PlaybackIntent::Play).await.unwrap();
    gateway.select_media(None).await.unwrap();
    gateway.ping(LocalInstant(1_000)).await.unwrap();
    gateway
        .send_intent(PlaybackIntent::Seek(Millis(60_000)))
        .await
        .unwrap();
    assert_eq!(
        recv(&mut server).await,
        ClientMessage::Play { request_id: 2 }
    );
    assert_eq!(
        recv(&mut server).await,
        ClientMessage::SelectMedia {
            request_id: 3,
            fingerprint: None
        }
    );
    assert_eq!(
        recv(&mut server).await,
        ClientMessage::TimePing {
            request_id: 4,
            client_sent_ms: 1_000
        }
    );
    assert_eq!(
        recv(&mut server).await,
        ClientMessage::Seek {
            request_id: 5,
            position_ms: 60_000
        }
    );
    for message in &server_script() {
        send(&mut server, message).await;
    }
    for want in expected_events() {
        assert_eq!(next_event(&mut events).await, Some(want));
    }
}

#[tokio::test]
async fn server_close_is_disconnected() {
    let (gateway, mut events, server) = connected().await;
    drop(server);
    assert_eq!(
        next_event(&mut events).await,
        Some(ServerEvent::Disconnected)
    );
    assert_eq!(next_event(&mut events).await, None);
    assert_eq!(
        gateway.send_intent(PlaybackIntent::Play).await,
        Err(GatewayError::Disconnected)
    );
}

#[tokio::test]
async fn close_while_waiting_fails_the_call() {
    let (gateway, _events, mut server) = connected().await;
    let join = gateway.join_room(code(), name("Bo"));
    let script = async {
        assert!(matches!(
            recv(&mut server).await,
            ClientMessage::JoinRoom { .. }
        ));
        drop(server);
    };
    let (result, ()) = tokio::join!(join, script);
    assert_eq!(result.unwrap_err(), GatewayError::Disconnected);
}

#[tokio::test]
async fn violations_disconnect() {
    let playback_other = ServerMessage::PlaybackChanged {
        revision: 3,
        active: Some(ActiveMediaDto {
            fingerprint: "other".into(),
            playback: PlaybackDto::Paused { at_ms: 0 },
        }),
    };
    let welcome = ServerMessage::Welcome {
        protocol_version: 1,
    };
    let bad_chat = ServerMessage::ChatPosted {
        message: ChatMessageDto {
            seq: 1,
            author: 1,
            author_name: "Ana".into(),
            text: String::new(),
            sent_at_server_ms: 50_000,
        },
    };
    let bad_media = ServerMessage::MediaAdded {
        revision: 3,
        item: MediaItemDto {
            fingerprint: "x".into(),
            title: "X".into(),
            duration_ms: 0,
        },
    };
    for case in 0..5 {
        let (_gateway, mut events, mut server) = joined(2).await;
        match case {
            0 => send_text(&mut server, "{nope").await,
            1 => send(&mut server, &playback_other).await,
            2 => send(&mut server, &welcome).await,
            3 => send(&mut server, &bad_chat).await,
            _ => send(&mut server, &bad_media).await,
        }
        assert_eq!(
            next_event(&mut events).await,
            Some(ServerEvent::Disconnected),
            "case {case}"
        );
    }
}

#[tokio::test]
async fn chat_goes_out_and_comes_back() {
    let (gateway, mut events, mut server) = joined(2).await;
    gateway
        .send_chat(ChatText::parse("hi").unwrap())
        .await
        .unwrap();
    assert_eq!(
        recv(&mut server).await,
        ClientMessage::SendChat {
            request_id: 2,
            text: "hi".into()
        }
    );
    send(
        &mut server,
        &ServerMessage::ChatPosted {
            message: ChatMessageDto {
                seq: 1,
                author: 1,
                author_name: "Ana".into(),
                text: "hi".into(),
                sent_at_server_ms: 50_000,
            },
        },
    )
    .await;
    assert_eq!(
        next_event(&mut events).await,
        Some(ServerEvent::Chat(ChatMessage {
            seq: ChatSeq(1),
            author: MemberId(1),
            author_name: name("Ana"),
            text: ChatText::parse("hi").unwrap(),
            sent_at: ServerInstant(50_000),
        }))
    );
}

#[tokio::test]
async fn leave_closes_quietly() {
    let (gateway, mut events, mut server) = joined(2).await;
    gateway.leave().await;
    assert!(matches!(
        recv(&mut server).await,
        ClientMessage::LeaveRoom { .. }
    ));
    let end = timeout(WAIT, server.next()).await.expect("timed out");
    assert!(matches!(end, None | Some(Err(_) | Ok(Message::Close(_)))));
    assert_eq!(next_event(&mut events).await, None);
}

#[tokio::test]
#[ignore = "needs network"]
async fn wss_handshake_reaches_a_public_server() {
    let result = WsGateway::connect("wss://echo.websocket.org", None).await;
    assert!(
        matches!(result, Err(ConnectError::Protocol(_))),
        "unexpected: {:?}",
        result.map(|_| ())
    );
}

#[tokio::test]
async fn leave_sends_leave_room_before_closing() {
    let (gateway, _events, mut server) = joined(2).await;
    gateway.leave().await;
    assert_eq!(
        recv(&mut server).await,
        ClientMessage::LeaveRoom { request_id: 2 }
    );
    let end = timeout(WAIT, server.next()).await.expect("timed out");
    assert!(matches!(end, None | Some(Err(_) | Ok(Message::Close(_)))));
}

#[tokio::test]
async fn a_snapshot_with_disconnected_members_maps_them() {
    let (gateway, _events, mut server) = connected().await;
    let join = gateway.join_room(code(), name("Bo"));
    let script = async {
        recv(&mut server).await;
        let mut room = snapshot(
            4,
            vec![member_dto(1, "Ana"), member_dto(2, "Bo")],
            Some(film_paused_at_0()),
        );
        room.disconnected = vec![2];
        send(
            &mut server,
            &ServerMessage::RoomJoined {
                request_id: 1,
                member_id: 1,
                reconnect_token: "token-9".into(),
                room,
            },
        )
        .await;
    };
    let (result, ()) = tokio::join!(join, script);
    assert_eq!(result.unwrap().disconnected, vec![MemberId(2)]);
}

#[tokio::test]
async fn presence_broadcasts_become_updates() {
    let (_gateway, mut events, mut server) = joined(2).await;
    send(
        &mut server,
        &ServerMessage::MemberDisconnected {
            revision: 3,
            member_id: 1,
        },
    )
    .await;
    send(
        &mut server,
        &ServerMessage::MemberReconnected {
            revision: 4,
            member_id: 1,
        },
    )
    .await;
    assert_eq!(
        next_event(&mut events).await,
        Some(ServerEvent::Update(RoomUpdate::MemberDisconnected {
            member: MemberId(1),
            revision: Revision(3),
        }))
    );
    assert_eq!(
        next_event(&mut events).await,
        Some(ServerEvent::Update(RoomUpdate::MemberReconnected {
            member: MemberId(1),
            revision: Revision(4),
        }))
    );
}

// ---- reconnecting ----

fn fast(give_up_after: Duration) -> Timing {
    Timing {
        idle_timeout: Duration::from_millis(300),
        first_retry: Duration::from_millis(20),
        max_retry: Duration::from_millis(100),
        give_up_after,
    }
}

async fn accept_on(listener: &TcpListener) -> Server {
    let (stream, _) = timeout(WAIT, listener.accept()).await.unwrap().unwrap();
    tokio_tungstenite::accept_async(stream).await.unwrap()
}

/// Accepts a redial on `listener`: hello, welcome, then returns the socket.
async fn redial(listener: &TcpListener) -> Server {
    let mut server = accept_on(listener).await;
    assert!(matches!(
        recv(&mut server).await,
        ClientMessage::Hello { .. }
    ));
    send(
        &mut server,
        &ServerMessage::Welcome {
            protocol_version: 1,
        },
    )
    .await;
    server
}

/// Like `joined`, but with explicit timing and the listener kept alive.
async fn joined_with(
    timing: Timing,
) -> (WsGateway, mpsc::Receiver<ServerEvent>, Server, TcpListener) {
    let (listener, url) = bind().await;
    let (client, server) = tokio::join!(
        WsGateway::connect_with(&url, None, timing),
        redial(&listener)
    );
    let (gateway, events) = client.unwrap();
    let mut server = server;
    let join = gateway.join_room(code(), name("Bo"));
    let script = async {
        assert!(matches!(
            recv(&mut server).await,
            ClientMessage::JoinRoom { request_id: 1, .. }
        ));
        send(
            &mut server,
            &ServerMessage::RoomJoined {
                request_id: 1,
                member_id: 2,
                reconnect_token: "token-2".into(),
                room: snapshot(
                    2,
                    vec![member_dto(1, "Ana"), member_dto(2, "Bo")],
                    Some(film_paused_at_0()),
                ),
            },
        )
        .await;
    };
    let (result, ()) = tokio::join!(join, script);
    result.unwrap();
    (gateway, events, server, listener)
}

fn rejoin_reply(revision: u64) -> ServerMessage {
    ServerMessage::RoomJoined {
        request_id: 1,
        member_id: 2,
        reconnect_token: "token-2".into(),
        room: snapshot(
            revision,
            vec![member_dto(1, "Ana"), member_dto(2, "Bo")],
            Some(film_paused_at_0()),
        ),
    }
}

async fn expect_rejoin_request(server: &mut Server) {
    assert_eq!(
        recv(server).await,
        ClientMessage::RejoinRoom {
            request_id: 1,
            code: "K7Q2XM".into(),
            member_id: 2,
            token: "token-2".into(),
        }
    );
}

#[tokio::test]
async fn a_dropped_connection_rejoins() {
    let (_gateway, mut events, server, listener) = joined_with(fast(Duration::from_secs(2))).await;
    drop(server);
    assert_eq!(
        next_event(&mut events).await,
        Some(ServerEvent::ConnectionLost)
    );
    let mut server = redial(&listener).await;
    expect_rejoin_request(&mut server).await;
    send(&mut server, &rejoin_reply(5)).await;
    match next_event(&mut events).await {
        Some(ServerEvent::Rejoined(parts)) => {
            assert_eq!(parts.revision, Revision(5));
            assert_eq!(parts.me, MemberId(2));
        }
        other => panic!("expected Rejoined, got {other:?}"),
    }
    // The new socket is live.
    send(
        &mut server,
        &ServerMessage::MemberLeft {
            revision: 6,
            member_id: 1,
            host: 2,
        },
    )
    .await;
    assert_eq!(
        next_event(&mut events).await,
        Some(ServerEvent::Update(RoomUpdate::MemberLeft {
            member: MemberId(1),
            host: MemberId(2),
            revision: Revision(6),
        }))
    );
}

#[tokio::test]
async fn a_refused_rejoin_is_final() {
    let (_gateway, mut events, server, listener) = joined_with(fast(Duration::from_secs(2))).await;
    drop(server);
    assert_eq!(
        next_event(&mut events).await,
        Some(ServerEvent::ConnectionLost)
    );
    let mut server = redial(&listener).await;
    expect_rejoin_request(&mut server).await;
    send(
        &mut server,
        &ServerMessage::Error {
            request_id: Some(1),
            code: ErrorCode::CannotRejoin,
            message: "seat gone".into(),
        },
    )
    .await;
    assert_eq!(
        next_event(&mut events).await,
        Some(ServerEvent::Disconnected)
    );
    assert_eq!(next_event(&mut events).await, None);
}

#[tokio::test]
async fn gives_up_after_the_window() {
    let (_gateway, mut events, server, listener) =
        joined_with(fast(Duration::from_millis(300))).await;
    drop(server);
    drop(listener);
    assert_eq!(
        next_event(&mut events).await,
        Some(ServerEvent::ConnectionLost)
    );
    let next = timeout(WAIT, events.recv())
        .await
        .expect("did not give up in time");
    assert_eq!(next, Some(ServerEvent::Disconnected));
    assert_eq!(next_event(&mut events).await, None);
}

#[tokio::test]
async fn leave_while_reconnecting_is_quiet() {
    let (gateway, mut events, server, listener) = joined_with(fast(Duration::from_secs(30))).await;
    drop(server);
    drop(listener);
    assert_eq!(
        next_event(&mut events).await,
        Some(ServerEvent::ConnectionLost)
    );
    timeout(WAIT, gateway.leave()).await.expect("leave hung");
    assert_eq!(next_event(&mut events).await, None);
}

#[tokio::test]
async fn a_silent_server_is_lost() {
    let (_gateway, mut events, _server, _listener) =
        joined_with(fast(Duration::from_secs(2))).await;
    let next = timeout(Duration::from_secs(1), events.recv())
        .await
        .expect("no idle timeout");
    assert_eq!(next, Some(ServerEvent::ConnectionLost));
}

#[tokio::test]
async fn requests_while_reconnecting_are_dropped() {
    let (gateway, mut events, server, listener) = joined_with(fast(Duration::from_secs(2))).await;
    drop(server);
    assert_eq!(
        next_event(&mut events).await,
        Some(ServerEvent::ConnectionLost)
    );
    assert_eq!(gateway.send_intent(PlaybackIntent::Play).await, Ok(()));
    let mut server = redial(&listener).await;
    expect_rejoin_request(&mut server).await;
    send(&mut server, &rejoin_reply(5)).await;
    assert!(matches!(
        next_event(&mut events).await,
        Some(ServerEvent::Rejoined(_))
    ));
    gateway.ping(LocalInstant(7)).await.unwrap();
    assert!(matches!(
        recv(&mut server).await,
        ClientMessage::TimePing {
            client_sent_ms: 7,
            ..
        }
    ));
}
