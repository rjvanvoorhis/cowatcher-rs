//! End-to-end tests over a real socket.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers outside #[test] fns; a panic is the failure report"
)]

use adapter_ws_server::{Broadcaster, Handlers, Passphrase, Timing, router};
use app::server::add_media::AddMedia;
use app::server::create_room::CreateRoom;
use app::server::disconnect_member::DisconnectMember;
use app::server::expire_member::ExpireMember;
use app::server::join_room::JoinRoom;
use app::server::leave_room::LeaveRoom;
use app::server::rejoin_room::RejoinRoom;
use app::server::select_media::SelectMedia;
use app::server::send_chat::SendChat;
use app::server::server_time::ServerTime;
use app::server::submit_intent::SubmitIntent;
use app::testing::{InMemoryRooms, ManualClock, SequentialIds};
use domain::time::{Millis, ServerInstant};
use futures_util::{SinkExt, StreamExt};
use protocol::{
    ActiveMediaDto, ChatMessageDto, ClientMessage, ErrorCode, MediaItemDto, MemberDto,
    PROTOCOL_VERSION, PlaybackDto, RoomSnapshot, ServerMessage,
};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Client = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn start() -> (SocketAddr, Arc<InMemoryRooms>) {
    let (addr, rooms, _clock) = start_with_clock().await;
    (addr, rooms)
}

async fn start_with_clock() -> (SocketAddr, Arc<InMemoryRooms>, Arc<ManualClock>) {
    start_with(None, Timing::default()).await
}

async fn start_timed(timing: Timing) -> (SocketAddr, Arc<InMemoryRooms>, Arc<ManualClock>) {
    start_with(None, timing).await
}

const SECRET: &str = "correct horse";

async fn start_protected() -> SocketAddr {
    start_with(Some(Passphrase::new(SECRET).unwrap()), Timing::default())
        .await
        .0
}

async fn start_with(
    passphrase: Option<Passphrase>,
    timing: Timing,
) -> (SocketAddr, Arc<InMemoryRooms>, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new(ServerInstant(50_000)));
    let rooms = Arc::new(InMemoryRooms::new());
    let ids = Arc::new(SequentialIds::new());
    let events = Arc::new(Broadcaster::new());
    let handlers = Handlers {
        create_room: CreateRoom::new(rooms.clone(), ids.clone(), events.clone()),
        join_room: JoinRoom::new(rooms.clone(), ids, events.clone()),
        leave_room: LeaveRoom::new(rooms.clone(), events.clone()),
        disconnect_member: DisconnectMember::new(rooms.clone(), clock.clone(), events.clone()),
        rejoin_room: RejoinRoom::new(rooms.clone(), events.clone()),
        expire_member: ExpireMember::new(rooms.clone(), clock.clone(), events.clone()),
        add_media: AddMedia::new(rooms.clone(), events.clone()),
        select_media: SelectMedia::new(rooms.clone(), events.clone()),
        submit_intent: SubmitIntent::new(rooms.clone(), clock.clone(), events.clone()),
        send_chat: SendChat::new(rooms.clone(), clock.clone(), events),
        server_time: ServerTime::new(clock.clone()),
    };
    let app = router(handlers, passphrase, timing);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (addr, rooms, clock)
}

async fn connect(addr: SocketAddr) -> Client {
    let (stream, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws"))
        .await
        .unwrap();
    stream
}

async fn send(client: &mut Client, message: &ClientMessage) {
    send_text(client, &serde_json::to_string(message).unwrap()).await;
}

async fn send_text(client: &mut Client, text: &str) {
    client.send(Message::Text(text.into())).await.unwrap();
}

async fn recv(client: &mut Client) -> ServerMessage {
    let frame = timeout(Duration::from_secs(5), client.next())
        .await
        .expect("timed out")
        .expect("stream ended")
        .expect("read error");
    match frame {
        Message::Text(text) => serde_json::from_str(text.as_str()).unwrap(),
        other => panic!("unexpected frame {other:?}"),
    }
}

fn hello() -> ClientMessage {
    hello_with(None)
}

fn hello_with(passphrase: Option<&str>) -> ClientMessage {
    ClientMessage::Hello {
        protocol_version: PROTOCOL_VERSION,
        passphrase: passphrase.map(str::to_owned),
    }
}

async fn expect_closed(client: &mut Client) {
    let next = timeout(Duration::from_secs(5), client.next())
        .await
        .expect("timed out");
    assert!(
        matches!(next, None | Some(Ok(Message::Close(_)) | Err(_))),
        "{next:?}"
    );
}

fn item(fingerprint: &str, duration_ms: u64) -> MediaItemDto {
    MediaItemDto {
        fingerprint: fingerprint.into(),
        title: "Movie".into(),
        duration_ms,
    }
}

fn create(request_id: u64, name: &str) -> ClientMessage {
    ClientMessage::CreateRoom {
        request_id,
        display_name: name.into(),
    }
}

fn expect_error(message: ServerMessage, want_id: Option<u64>, want_code: &ErrorCode) {
    match message {
        ServerMessage::Error {
            request_id, code, ..
        } => {
            assert_eq!(request_id, want_id);
            assert_eq!(&code, want_code);
        }
        other => panic!("expected error, got {other:?}"),
    }
}

async fn ready(addr: SocketAddr) -> Client {
    let mut client = connect(addr).await;
    send(&mut client, &hello()).await;
    assert_eq!(
        recv(&mut client).await,
        ServerMessage::Welcome {
            protocol_version: 1
        }
    );
    client
}

#[tokio::test]
async fn hello_then_create_room() {
    let (addr, rooms) = start().await;
    let mut client = ready(addr).await;
    send(&mut client, &create(1, "  Ana  ")).await;
    assert_eq!(
        recv(&mut client).await,
        ServerMessage::RoomCreated {
            request_id: 1,
            member_id: 1,
            reconnect_token: "token-1".into(),
            room: RoomSnapshot {
                code: "AAAAAA".into(),
                host: 1,
                revision: 0,
                members: vec![MemberDto {
                    id: 1,
                    display_name: "Ana".into()
                }],
                disconnected: vec![],
                media: vec![],
                active: None,
                chat: vec![],
            },
        }
    );
    assert_eq!(rooms.len(), 1);
}

#[tokio::test]
async fn create_before_hello() {
    let (addr, _rooms) = start().await;
    let mut client = connect(addr).await;
    send(&mut client, &create(1, "Ana")).await;
    expect_error(recv(&mut client).await, Some(1), &ErrorCode::HelloRequired);
    send(&mut client, &hello()).await;
    assert_eq!(
        recv(&mut client).await,
        ServerMessage::Welcome {
            protocol_version: 1
        }
    );
}

#[tokio::test]
async fn unsupported_version_closes() {
    let (addr, _rooms) = start().await;
    let mut client = connect(addr).await;
    send(
        &mut client,
        &ClientMessage::Hello {
            protocol_version: 999,
            passphrase: None,
        },
    )
    .await;
    expect_error(
        recv(&mut client).await,
        None,
        &ErrorCode::UnsupportedVersion,
    );
    expect_closed(&mut client).await;
}

#[tokio::test]
async fn the_right_passphrase_is_welcomed() {
    let addr = start_protected().await;
    let mut client = connect(addr).await;
    send(&mut client, &hello_with(Some(SECRET))).await;
    assert_eq!(
        recv(&mut client).await,
        ServerMessage::Welcome {
            protocol_version: 1
        }
    );
    send(&mut client, &create(1, "Ana")).await;
    assert!(matches!(
        recv(&mut client).await,
        ServerMessage::RoomCreated { .. }
    ));
}

#[tokio::test]
async fn a_wrong_passphrase_closes() {
    let addr = start_protected().await;
    let mut client = connect(addr).await;
    send(&mut client, &hello_with(Some("correct horsE"))).await;
    expect_error(recv(&mut client).await, None, &ErrorCode::WrongPassphrase);
    expect_closed(&mut client).await;
}

#[tokio::test]
async fn a_missing_passphrase_closes() {
    let addr = start_protected().await;
    let mut client = connect(addr).await;
    send(&mut client, &hello_with(None)).await;
    expect_error(recv(&mut client).await, None, &ErrorCode::WrongPassphrase);
    expect_closed(&mut client).await;
}

#[tokio::test]
async fn requests_before_hello_still_need_hello() {
    let addr = start_protected().await;
    let mut client = connect(addr).await;
    send(&mut client, &create(1, "Ana")).await;
    expect_error(recv(&mut client).await, Some(1), &ErrorCode::HelloRequired);
    send(&mut client, &hello_with(Some(SECRET))).await;
    assert_eq!(
        recv(&mut client).await,
        ServerMessage::Welcome {
            protocol_version: 1
        }
    );
}

#[tokio::test]
async fn the_version_is_checked_before_the_passphrase() {
    let addr = start_protected().await;
    let mut client = connect(addr).await;
    send(
        &mut client,
        &ClientMessage::Hello {
            protocol_version: 999,
            passphrase: Some("nope".into()),
        },
    )
    .await;
    expect_error(
        recv(&mut client).await,
        None,
        &ErrorCode::UnsupportedVersion,
    );
    expect_closed(&mut client).await;
}

#[tokio::test]
async fn an_open_server_ignores_a_passphrase() {
    let (addr, _rooms) = start().await;
    let mut client = connect(addr).await;
    send(&mut client, &hello_with(Some("anything"))).await;
    assert_eq!(
        recv(&mut client).await,
        ServerMessage::Welcome {
            protocol_version: 1
        }
    );
}

#[tokio::test]
async fn malformed_text() {
    let (addr, _rooms) = start().await;
    let mut client = connect(addr).await;
    send_text(&mut client, "not json").await;
    expect_error(recv(&mut client).await, None, &ErrorCode::MalformedMessage);
}

#[tokio::test]
async fn invalid_requests() {
    let (addr, rooms) = start().await;
    let mut client = ready(addr).await;
    let cases = [(10, create(10, "   "))];
    for (id, message) in cases {
        send(&mut client, &message).await;
        expect_error(
            recv(&mut client).await,
            Some(id),
            &ErrorCode::InvalidRequest,
        );
        assert!(rooms.is_empty());
    }
}

#[tokio::test]
async fn second_create_is_refused() {
    let (addr, rooms) = start().await;
    let mut client = ready(addr).await;
    send(&mut client, &create(1, "Ana")).await;
    assert!(matches!(
        recv(&mut client).await,
        ServerMessage::RoomCreated { .. }
    ));
    send(&mut client, &create(2, "Ana")).await;
    expect_error(recv(&mut client).await, Some(2), &ErrorCode::AlreadyInRoom);
    assert_eq!(rooms.len(), 1);
}

#[tokio::test]
async fn leaving_deletes_the_room() {
    let (addr, rooms) = start().await;
    let mut client = ready(addr).await;
    send(&mut client, &create(1, "Ana")).await;
    assert!(matches!(
        recv(&mut client).await,
        ServerMessage::RoomCreated { .. }
    ));
    assert_eq!(rooms.len(), 1);
    send(&mut client, &ClientMessage::LeaveRoom { request_id: 2 }).await;
    assert_eq!(
        recv(&mut client).await,
        ServerMessage::Left { request_id: 2 }
    );
    for _ in 0..200 {
        if rooms.is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("room was not deleted after the client left");
}

#[tokio::test]
async fn two_connections_two_rooms() {
    let (addr, rooms) = start().await;
    let mut first = ready(addr).await;
    send(&mut first, &create(1, "Ana")).await;
    let mut second = ready(addr).await;
    let ServerMessage::RoomCreated { room: a, .. } = recv(&mut first).await else {
        panic!("expected room_created");
    };
    send(&mut second, &create(1, "Bo")).await;
    let ServerMessage::RoomCreated { room: b, .. } = recv(&mut second).await else {
        panic!("expected room_created");
    };
    assert_eq!(a.code, "AAAAAA");
    assert_eq!(b.code, "AAAAAB");
    assert_eq!(rooms.len(), 2);
}

fn join(request_id: u64, code: &str, name: &str) -> ClientMessage {
    ClientMessage::JoinRoom {
        request_id,
        code: code.into(),
        display_name: name.into(),
    }
}

fn member(id: u64, name: &str) -> MemberDto {
    MemberDto {
        id,
        display_name: name.into(),
    }
}

/// Connects, says hello, and creates a room; returns the client.
async fn host(addr: SocketAddr, name: &str) -> Client {
    let mut client = ready(addr).await;
    send(&mut client, &create(1, name)).await;
    assert!(matches!(
        recv(&mut client).await,
        ServerMessage::RoomCreated { .. }
    ));
    client
}

/// Connects, says hello, joins `AAAAAA`, and returns the client and its reply.
async fn joiner(addr: SocketAddr, name: &str) -> (Client, ServerMessage) {
    let mut client = ready(addr).await;
    send(&mut client, &join(2, "AAAAAA", name)).await;
    let reply = recv(&mut client).await;
    (client, reply)
}

#[tokio::test]
async fn join_room_and_broadcast() {
    let (addr, _rooms) = start().await;
    let mut ana = host(addr, "Ana").await;
    let mut bo = ready(addr).await;
    send(&mut bo, &join(5, "aaa-aaa", "Bo")).await;
    assert_eq!(
        recv(&mut bo).await,
        ServerMessage::RoomJoined {
            request_id: 5,
            member_id: 2,
            reconnect_token: "token-2".into(),
            room: RoomSnapshot {
                code: "AAAAAA".into(),
                host: 1,
                revision: 1,
                members: vec![member(1, "Ana"), member(2, "Bo")],
                disconnected: vec![],
                media: vec![],
                active: None,
                chat: vec![],
            },
        }
    );
    assert_eq!(
        recv(&mut ana).await,
        ServerMessage::MemberJoined {
            revision: 1,
            member: member(2, "Bo"),
        }
    );
}

#[tokio::test]
async fn joiner_does_not_get_its_own_join() {
    let (addr, _rooms) = start().await;
    let _ana = host(addr, "Ana").await;
    let (mut bo, reply) = joiner(addr, "Bo").await;
    assert!(matches!(reply, ServerMessage::RoomJoined { .. }));
    let (_cy, reply) = joiner(addr, "Cy").await;
    assert!(matches!(reply, ServerMessage::RoomJoined { .. }));
    assert_eq!(
        recv(&mut bo).await,
        ServerMessage::MemberJoined {
            revision: 2,
            member: member(3, "Cy"),
        }
    );
}

#[tokio::test]
async fn host_leaving_passes_host() {
    let (addr, _rooms) = start().await;
    let mut ana = host(addr, "Ana").await;
    let (mut bo, _) = joiner(addr, "Bo").await;
    assert!(matches!(
        recv(&mut ana).await,
        ServerMessage::MemberJoined { .. }
    ));
    send(&mut ana, &ClientMessage::LeaveRoom { request_id: 8 }).await;
    assert_eq!(recv(&mut ana).await, ServerMessage::Left { request_id: 8 });
    assert_eq!(
        recv(&mut bo).await,
        ServerMessage::MemberLeft {
            revision: 2,
            member_id: 1,
            host: 2,
        }
    );
}

#[tokio::test]
async fn member_leaving_is_broadcast() {
    let (addr, _rooms) = start().await;
    let mut ana = host(addr, "Ana").await;
    let (mut bo, _) = joiner(addr, "Bo").await;
    let (mut cy, _) = joiner(addr, "Cy").await;
    // Ana saw both joins; Bo saw Cy's.
    for _ in 0..2 {
        assert!(matches!(
            recv(&mut ana).await,
            ServerMessage::MemberJoined { .. }
        ));
    }
    assert!(matches!(
        recv(&mut bo).await,
        ServerMessage::MemberJoined { .. }
    ));
    send(&mut bo, &ClientMessage::LeaveRoom { request_id: 8 }).await;
    assert_eq!(recv(&mut bo).await, ServerMessage::Left { request_id: 8 });
    let left = ServerMessage::MemberLeft {
        revision: 3,
        member_id: 2,
        host: 1,
    };
    assert_eq!(recv(&mut ana).await, left);
    assert_eq!(recv(&mut cy).await, left);
}

#[tokio::test]
async fn join_errors() {
    let (addr, _rooms) = start().await;
    let _ana = host(addr, "Ana").await;
    let mut client = ready(addr).await;
    send(&mut client, &join(1, "ZZZZZZ", "Bo")).await;
    expect_error(recv(&mut client).await, Some(1), &ErrorCode::RoomNotFound);
    send(&mut client, &join(2, "!!", "Bo")).await;
    expect_error(recv(&mut client).await, Some(2), &ErrorCode::InvalidRequest);
    send(&mut client, &join(3, "AAAAAA", "   ")).await;
    expect_error(recv(&mut client).await, Some(3), &ErrorCode::InvalidRequest);
    send(&mut client, &join(4, "AAAAAA", "Bo")).await;
    assert!(matches!(
        recv(&mut client).await,
        ServerMessage::RoomJoined { request_id: 4, .. }
    ));
}

#[tokio::test]
async fn join_before_hello() {
    let (addr, _rooms) = start().await;
    let mut client = connect(addr).await;
    send(&mut client, &join(9, "AAAAAA", "Bo")).await;
    expect_error(recv(&mut client).await, Some(9), &ErrorCode::HelloRequired);
}

#[tokio::test]
async fn join_while_in_room() {
    let (addr, _rooms) = start().await;
    let mut ana = host(addr, "Ana").await;
    send(&mut ana, &join(8, "AAAAAA", "Ana")).await;
    expect_error(recv(&mut ana).await, Some(8), &ErrorCode::AlreadyInRoom);
}

#[tokio::test]
async fn room_full() {
    let (addr, _rooms) = start().await;
    let _ana = host(addr, "Ana").await;
    let mut clients = Vec::new();
    for i in 1..16 {
        let (client, reply) = joiner(addr, &format!("M{i}")).await;
        assert!(
            matches!(reply, ServerMessage::RoomJoined { .. }),
            "{reply:?}"
        );
        clients.push(client);
    }
    let (_client, reply) = joiner(addr, "Late").await;
    expect_error(reply, Some(2), &ErrorCode::RoomFull);
}

fn select(request_id: u64, fingerprint: Option<&str>) -> ClientMessage {
    ClientMessage::SelectMedia {
        request_id,
        fingerprint: fingerprint.map(Into::into),
    }
}

fn changed(revision: u64, playback: PlaybackDto) -> ServerMessage {
    ServerMessage::PlaybackChanged {
        revision,
        active: Some(ActiveMediaDto {
            fingerprint: "sha256:abc".into(),
            playback,
        }),
    }
}

fn add(request_id: u64, item: MediaItemDto) -> ClientMessage {
    ClientMessage::AddMedia { request_id, item }
}

fn added(revision: u64, item: MediaItemDto) -> ServerMessage {
    ServerMessage::MediaAdded { revision, item }
}

fn accepted(request_id: u64, revision: u64) -> ServerMessage {
    ServerMessage::Accepted {
        request_id,
        revision,
    }
}

fn paused(at_ms: u64) -> PlaybackDto {
    PlaybackDto::Paused { at_ms }
}

/// Ana creates a room and adds one item, Bo joins, and Ana's `member_joined`
/// is drained. The room's revision is 2.
async fn room_with_item(addr: SocketAddr) -> (Client, Client) {
    let mut ana = host(addr, "Ana").await;
    send(&mut ana, &add(2, item("sha256:abc", 5_400_000))).await;
    assert_eq!(recv(&mut ana).await, accepted(2, 1));
    assert_eq!(
        recv(&mut ana).await,
        added(1, item("sha256:abc", 5_400_000))
    );
    let (bo, reply) = joiner(addr, "Bo").await;
    assert!(matches!(reply, ServerMessage::RoomJoined { .. }));
    assert!(matches!(
        recv(&mut ana).await,
        ServerMessage::MemberJoined { .. }
    ));
    (ana, bo)
}

#[tokio::test]
async fn host_selects_media() {
    let (addr, _rooms) = start().await;
    let (mut ana, mut bo) = room_with_item(addr).await;
    send(&mut ana, &select(4, Some("sha256:abc"))).await;
    assert_eq!(recv(&mut ana).await, accepted(4, 3));
    assert_eq!(recv(&mut ana).await, changed(3, paused(0)));
    assert_eq!(recv(&mut bo).await, changed(3, paused(0)));
}

#[tokio::test]
async fn member_plays_pauses_seeks() {
    let (addr, _rooms, clock) = start_with_clock().await;
    let (mut ana, mut bo) = room_with_item(addr).await;
    send(&mut ana, &select(4, Some("sha256:abc"))).await;
    recv(&mut ana).await;
    recv(&mut ana).await;
    recv(&mut bo).await;

    clock.set(ServerInstant(51_234));
    send(&mut bo, &ClientMessage::Play { request_id: 5 }).await;
    let playing = PlaybackDto::Playing {
        from_ms: 0,
        since_server_ms: 51_234,
    };
    assert_eq!(recv(&mut bo).await, accepted(5, 4));
    assert_eq!(recv(&mut bo).await, changed(4, playing.clone()));
    assert_eq!(recv(&mut ana).await, changed(4, playing));

    clock.advance(Millis(10_000));
    send(&mut ana, &ClientMessage::Pause { request_id: 6 }).await;
    assert_eq!(recv(&mut ana).await, accepted(6, 5));
    assert_eq!(recv(&mut ana).await, changed(5, paused(10_000)));
    assert_eq!(recv(&mut bo).await, changed(5, paused(10_000)));

    send(
        &mut bo,
        &ClientMessage::Seek {
            request_id: 7,
            position_ms: 60_000,
        },
    )
    .await;
    assert_eq!(recv(&mut bo).await, accepted(7, 6));
    assert_eq!(recv(&mut bo).await, changed(6, paused(60_000)));
    assert_eq!(recv(&mut ana).await, changed(6, paused(60_000)));
}

#[tokio::test]
async fn noop_is_accepted_without_broadcast() {
    let (addr, _rooms) = start().await;
    let (mut ana, mut bo) = room_with_item(addr).await;
    send(&mut ana, &select(4, Some("sha256:abc"))).await;
    recv(&mut ana).await;
    recv(&mut ana).await;
    recv(&mut bo).await;

    send(&mut ana, &ClientMessage::Pause { request_id: 5 }).await;
    assert_eq!(recv(&mut ana).await, accepted(5, 3));
    send(&mut ana, &ClientMessage::Play { request_id: 6 }).await;
    assert_eq!(recv(&mut ana).await, accepted(6, 4));
    // Bo's next message is the play broadcast: nothing was sent for the no-op.
    assert_eq!(
        recv(&mut bo).await,
        changed(
            4,
            PlaybackDto::Playing {
                from_ms: 0,
                since_server_ms: 50_000
            }
        )
    );
}

#[tokio::test]
async fn clear_selection() {
    let (addr, _rooms) = start().await;
    let (mut ana, mut bo) = room_with_item(addr).await;
    send(&mut ana, &select(4, Some("sha256:abc"))).await;
    recv(&mut ana).await;
    recv(&mut ana).await;
    recv(&mut bo).await;

    send(&mut ana, &select(5, None)).await;
    let cleared = ServerMessage::PlaybackChanged {
        revision: 4,
        active: None,
    };
    assert_eq!(recv(&mut ana).await, accepted(5, 4));
    assert_eq!(recv(&mut ana).await, cleared);
    assert_eq!(recv(&mut bo).await, cleared);
}

#[tokio::test]
async fn playback_errors() {
    let (addr, _rooms) = start().await;
    let (mut ana, mut bo) = room_with_item(addr).await;

    send(&mut bo, &select(1, Some("sha256:abc"))).await;
    expect_error(recv(&mut bo).await, Some(1), &ErrorCode::NotHost);

    send(&mut ana, &ClientMessage::Play { request_id: 2 }).await;
    expect_error(recv(&mut ana).await, Some(2), &ErrorCode::NoActiveMedia);

    send(&mut ana, &select(3, Some("sha256:zzz"))).await;
    expect_error(recv(&mut ana).await, Some(3), &ErrorCode::InvalidRequest);

    send(&mut ana, &select(4, Some("sha256:abc"))).await;
    assert_eq!(recv(&mut ana).await, accepted(4, 3));
    recv(&mut ana).await;

    send(
        &mut ana,
        &ClientMessage::Seek {
            request_id: 5,
            position_ms: 5_400_001,
        },
    )
    .await;
    expect_error(recv(&mut ana).await, Some(5), &ErrorCode::InvalidRequest);

    send(
        &mut ana,
        &ClientMessage::Seek {
            request_id: 6,
            position_ms: 5_400_000,
        },
    )
    .await;
    assert_eq!(recv(&mut ana).await, accepted(6, 4));
    recv(&mut ana).await;
    send(&mut ana, &ClientMessage::Play { request_id: 7 }).await;
    expect_error(recv(&mut ana).await, Some(7), &ErrorCode::InvalidRequest);
}

#[tokio::test]
async fn playback_requires_a_room() {
    let (addr, _rooms) = start().await;
    let mut client = connect(addr).await;
    send(&mut client, &ClientMessage::Play { request_id: 1 }).await;
    expect_error(recv(&mut client).await, Some(1), &ErrorCode::HelloRequired);
    send(&mut client, &hello()).await;
    recv(&mut client).await;
    send(&mut client, &ClientMessage::Play { request_id: 2 }).await;
    expect_error(recv(&mut client).await, Some(2), &ErrorCode::NotInRoom);
}

fn ping(request_id: u64, client_sent_ms: u64) -> ClientMessage {
    ClientMessage::TimePing {
        request_id,
        client_sent_ms,
    }
}

fn pong(request_id: u64, client_sent_ms: u64, server_ms: u64) -> ServerMessage {
    ServerMessage::TimePong {
        request_id,
        client_sent_ms,
        server_ms,
    }
}

#[tokio::test]
async fn time_ping_before_hello() {
    let (addr, _rooms) = start().await;
    let mut client = connect(addr).await;
    send(&mut client, &ping(9, 1_000)).await;
    expect_error(recv(&mut client).await, Some(9), &ErrorCode::HelloRequired);
}

#[tokio::test]
async fn time_ping_when_ready() {
    let (addr, _rooms) = start().await;
    let mut client = ready(addr).await;
    send(&mut client, &ping(9, 1_000)).await;
    assert_eq!(recv(&mut client).await, pong(9, 1_000, 50_000));
}

#[tokio::test]
async fn time_ping_in_room_follows_clock() {
    let (addr, _rooms, clock) = start_with_clock().await;
    let (mut ana, mut bo) = room_with_item(addr).await;
    clock.advance(Millis(120));
    send(&mut ana, &ping(9, 1_000)).await;
    assert_eq!(recv(&mut ana).await, pong(9, 1_000, 50_120));
    // A ping is never broadcast: bo's next message is its own reply.
    send(&mut bo, &ping(10, 2_000)).await;
    assert_eq!(recv(&mut bo).await, pong(10, 2_000, 50_120));
}

fn chat(request_id: u64, text: &str) -> ClientMessage {
    ClientMessage::SendChat {
        request_id,
        text: text.into(),
    }
}

fn posted_dto(seq: u64, author: u64, name: &str, text: &str, at: u64) -> ChatMessageDto {
    ChatMessageDto {
        seq,
        author,
        author_name: name.into(),
        text: text.into(),
        sent_at_server_ms: at,
    }
}

fn posted(seq: u64, author: u64, name: &str, text: &str, at: u64) -> ServerMessage {
    ServerMessage::ChatPosted {
        message: posted_dto(seq, author, name, text, at),
    }
}

#[tokio::test]
async fn chat_is_accepted_then_broadcast_to_everyone() {
    let (addr, _rooms, clock) = start_with_clock().await;
    let (mut ana, mut bo) = room_with_item(addr).await;
    clock.set(ServerInstant(51_000));
    send(&mut bo, &chat(5, "  hi Ana ")).await;
    assert_eq!(recv(&mut bo).await, accepted(5, 2));
    assert_eq!(recv(&mut bo).await, posted(1, 2, "Bo", "hi Ana", 51_000));
    assert_eq!(recv(&mut ana).await, posted(1, 2, "Bo", "hi Ana", 51_000));

    send(&mut ana, &chat(6, "hello")).await;
    assert_eq!(recv(&mut ana).await, accepted(6, 2));
    assert_eq!(recv(&mut ana).await, posted(2, 1, "Ana", "hello", 51_000));
    assert_eq!(recv(&mut bo).await, posted(2, 1, "Ana", "hello", 51_000));
}

#[tokio::test]
async fn chat_is_in_a_later_snapshot() {
    let (addr, _rooms) = start().await;
    let (mut ana, mut bo) = room_with_item(addr).await;
    send(&mut bo, &chat(5, "hi")).await;
    recv(&mut bo).await;
    recv(&mut bo).await;
    recv(&mut ana).await;

    let (_cy, reply) = joiner(addr, "Cy").await;
    let ServerMessage::RoomJoined { room, .. } = reply else {
        panic!("expected RoomJoined, got {reply:?}");
    };
    assert_eq!(room.chat, vec![posted_dto(1, 2, "Bo", "hi", 50_000)]);
}

#[tokio::test]
async fn invalid_chat_is_refused_without_broadcast() {
    let (addr, _rooms) = start().await;
    let (mut ana, mut bo) = room_with_item(addr).await;
    send(&mut bo, &chat(5, " \n ")).await;
    expect_error(recv(&mut bo).await, Some(5), &ErrorCode::InvalidRequest);
    send(&mut bo, &chat(6, &"a".repeat(2001))).await;
    expect_error(recv(&mut bo).await, Some(6), &ErrorCode::InvalidRequest);

    send(&mut ana, &chat(7, "ok")).await;
    // Bo's next message is Ana's chat: nothing went out for the invalid ones,
    // and seq 1 was not used up.
    assert_eq!(recv(&mut bo).await, posted(1, 1, "Ana", "ok", 50_000));
}

#[tokio::test]
async fn chat_requires_hello_and_a_room() {
    let (addr, _rooms) = start().await;
    let mut client = connect(addr).await;
    send(&mut client, &chat(1, "x")).await;
    expect_error(recv(&mut client).await, Some(1), &ErrorCode::HelloRequired);

    let mut client = ready(addr).await;
    send(&mut client, &chat(2, "x")).await;
    expect_error(recv(&mut client).await, Some(2), &ErrorCode::NotInRoom);
}

fn rejoin(request_id: u64, code: &str, member_id: u64, token: &str) -> ClientMessage {
    ClientMessage::RejoinRoom {
        request_id,
        code: code.into(),
        member_id,
        token: token.into(),
    }
}

/// Waits until `client` is quiet for 300 ms; panics if anything arrives.
async fn expect_silence(client: &mut Client) {
    let next = timeout(Duration::from_millis(300), client.next()).await;
    assert!(next.is_err(), "unexpected message: {next:?}");
}

/// Ana hosts `AAAAAA` and Bo joins as member 2 (token `token-2`); Ana's
/// `member_joined` is drained. The room's revision is 1.
async fn ana_and_bo(addr: SocketAddr) -> (Client, Client) {
    let mut ana = host(addr, "Ana").await;
    let (bo, reply) = joiner(addr, "Bo").await;
    assert!(matches!(reply, ServerMessage::RoomJoined { .. }));
    assert!(matches!(
        recv(&mut ana).await,
        ServerMessage::MemberJoined { .. }
    ));
    (ana, bo)
}

fn disconnected(revision: u64, member_id: u64) -> ServerMessage {
    ServerMessage::MemberDisconnected {
        revision,
        member_id,
    }
}

#[tokio::test]
async fn leave_room_outside_a_room_is_not_in_room() {
    let (addr, _rooms) = start().await;
    let mut client = ready(addr).await;
    send(&mut client, &ClientMessage::LeaveRoom { request_id: 3 }).await;
    expect_error(recv(&mut client).await, Some(3), &ErrorCode::NotInRoom);
}

#[tokio::test]
async fn leave_room_before_hello_needs_hello() {
    let (addr, _rooms) = start().await;
    let mut client = connect(addr).await;
    send(&mut client, &ClientMessage::LeaveRoom { request_id: 3 }).await;
    expect_error(recv(&mut client).await, Some(3), &ErrorCode::HelloRequired);
}

#[tokio::test]
async fn rejoin_inside_a_room_is_already_in_room() {
    let (addr, _rooms) = start().await;
    let mut ana = host(addr, "Ana").await;
    send(&mut ana, &rejoin(3, "AAAAAA", 1, "token-1")).await;
    expect_error(recv(&mut ana).await, Some(3), &ErrorCode::AlreadyInRoom);
}

#[tokio::test]
async fn a_dropped_member_is_held_and_announced() {
    let (addr, rooms) = start().await;
    let (mut ana, mut bo) = ana_and_bo(addr).await;
    bo.close(None).await.unwrap();
    drop(bo);
    assert_eq!(recv(&mut ana).await, disconnected(2, 2));
    assert_eq!(rooms.len(), 1);
}

#[tokio::test]
async fn a_drop_while_playing_pauses_the_room() {
    let (addr, _rooms, clock) = start_with_clock().await;
    let (mut ana, mut bo) = room_with_item(addr).await;
    send(&mut ana, &select(4, Some("sha256:abc"))).await;
    assert_eq!(recv(&mut ana).await, accepted(4, 3));
    recv(&mut ana).await;
    recv(&mut bo).await;
    send(&mut ana, &ClientMessage::Play { request_id: 5 }).await;
    assert_eq!(recv(&mut ana).await, accepted(5, 4));
    recv(&mut ana).await;
    clock.advance(Millis(5_000));
    bo.close(None).await.unwrap();
    drop(bo);
    assert_eq!(recv(&mut ana).await, disconnected(5, 2));
    assert_eq!(recv(&mut ana).await, changed(6, paused(5_000)));
}

#[tokio::test]
async fn rejoin_restores_the_seat() {
    let (addr, _rooms) = start().await;
    let (mut ana, mut bo) = ana_and_bo(addr).await;
    bo.close(None).await.unwrap();
    drop(bo);
    assert_eq!(recv(&mut ana).await, disconnected(2, 2));

    let mut bo = ready(addr).await;
    send(&mut bo, &rejoin(6, "AAAAAA", 2, "token-2")).await;
    let ServerMessage::RoomJoined {
        request_id,
        member_id,
        room,
        reconnect_token,
    } = recv(&mut bo).await
    else {
        panic!("expected room_joined");
    };
    assert_eq!((request_id, member_id), (6, 2));
    assert_eq!(reconnect_token, "token-2");
    assert_eq!(room.disconnected, Vec::<u64>::new());
    assert_eq!(
        recv(&mut ana).await,
        ServerMessage::MemberReconnected {
            revision: 3,
            member_id: 2,
        }
    );
}

#[tokio::test]
async fn rejoin_with_a_wrong_token_is_refused() {
    let (addr, _rooms) = start().await;
    let _ana = host(addr, "Ana").await;
    let mut client = ready(addr).await;
    send(&mut client, &rejoin(3, "AAAAAA", 1, "wrong")).await;
    expect_error(recv(&mut client).await, Some(3), &ErrorCode::CannotRejoin);
    send(&mut client, &rejoin(4, "BBBBBB", 1, "token-1")).await;
    expect_error(recv(&mut client).await, Some(4), &ErrorCode::RoomNotFound);
    send(&mut client, &rejoin(5, "!!", 1, "token-1")).await;
    expect_error(recv(&mut client).await, Some(5), &ErrorCode::InvalidRequest);
}

#[tokio::test]
async fn rejoin_takes_over_a_live_seat() {
    let (addr, _rooms) = start().await;
    let (mut ana, mut bo) = ana_and_bo(addr).await;
    let mut bo2 = ready(addr).await;
    send(&mut bo2, &rejoin(6, "AAAAAA", 2, "token-2")).await;
    assert!(matches!(
        recv(&mut bo2).await,
        ServerMessage::RoomJoined { member_id: 2, .. }
    ));
    expect_closed(&mut bo).await;
    expect_silence(&mut ana).await;
}

#[tokio::test]
async fn an_expired_member_leaves() {
    let timing = Timing {
        expiry_delay: Duration::from_millis(300),
        ..Timing::default()
    };
    let (addr, _rooms, clock) = start_timed(timing).await;
    let (mut ana, mut bo) = ana_and_bo(addr).await;
    bo.close(None).await.unwrap();
    drop(bo);
    assert_eq!(recv(&mut ana).await, disconnected(2, 2));
    clock.advance(Millis(120_000));
    assert_eq!(
        recv(&mut ana).await,
        ServerMessage::MemberLeft {
            revision: 3,
            member_id: 2,
            host: 1,
        }
    );
}

#[tokio::test]
async fn an_idle_connection_is_closed() {
    let timing = Timing {
        idle_timeout: Duration::from_millis(300),
        ..Timing::default()
    };
    let (addr, _rooms, _clock) = start_timed(timing).await;
    let mut client = ready(addr).await;
    expect_closed(&mut client).await;
}

#[tokio::test]
async fn host_adds_media_and_everyone_hears() {
    let (addr, _rooms) = start().await;
    let (mut ana, mut bo) = ana_and_bo(addr).await;
    send(&mut ana, &add(3, item("sha256:abc", 5_400_000))).await;
    assert_eq!(recv(&mut ana).await, accepted(3, 2));
    assert_eq!(
        recv(&mut ana).await,
        added(2, item("sha256:abc", 5_400_000))
    );
    assert_eq!(recv(&mut bo).await, added(2, item("sha256:abc", 5_400_000)));

    let (_cy, reply) = joiner(addr, "Cy").await;
    let ServerMessage::RoomJoined { room, .. } = reply else {
        panic!("expected RoomJoined, got {reply:?}");
    };
    assert_eq!(room.media, vec![item("sha256:abc", 5_400_000)]);
}

#[tokio::test]
async fn add_media_errors() {
    let (addr, _rooms) = start().await;
    let (mut ana, mut bo) = ana_and_bo(addr).await;

    send(&mut bo, &add(1, item("a", 1))).await;
    expect_error(recv(&mut bo).await, Some(1), &ErrorCode::NotHost);

    send(&mut ana, &add(2, item("a", 0))).await;
    expect_error(recv(&mut ana).await, Some(2), &ErrorCode::InvalidRequest);
    send(&mut ana, &add(3, item("", 1))).await;
    expect_error(recv(&mut ana).await, Some(3), &ErrorCode::InvalidRequest);

    send(&mut ana, &add(4, item("a", 1))).await;
    recv(&mut ana).await;
    recv(&mut ana).await;

    send(&mut ana, &add(5, item("a", 5))).await;
    expect_error(recv(&mut ana).await, Some(5), &ErrorCode::InvalidRequest);
}

#[tokio::test]
async fn add_media_requires_hello_and_a_room() {
    let (addr, _rooms) = start().await;
    let mut client = connect(addr).await;
    send(&mut client, &add(1, item("a", 1))).await;
    expect_error(recv(&mut client).await, Some(1), &ErrorCode::HelloRequired);

    let mut client = ready(addr).await;
    send(&mut client, &add(2, item("a", 1))).await;
    expect_error(recv(&mut client).await, Some(2), &ErrorCode::NotInRoom);
}

#[tokio::test]
async fn malformed_add_media() {
    let (addr, _rooms) = start().await;
    let mut client = ready(addr).await;
    send_text(&mut client, r#"{"type":"add_media","request_id":1}"#).await;
    expect_error(recv(&mut client).await, None, &ErrorCode::MalformedMessage);
}
