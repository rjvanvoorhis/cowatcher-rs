//! End-to-end tests over a real socket.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers outside #[test] fns; a panic is the failure report"
)]

use adapter_ws_server::{Broadcaster, Handlers, router};
use app::server::create_room::CreateRoom;
use app::server::join_room::JoinRoom;
use app::server::leave_room::LeaveRoom;
use app::testing::{InMemoryRooms, SequentialIds};
use futures_util::{SinkExt, StreamExt};
use protocol::{
    ClientMessage, ErrorCode, MediaItemDto, MemberDto, PROTOCOL_VERSION, RoomSnapshot,
    ServerMessage,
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
    let rooms = Arc::new(InMemoryRooms::new());
    let ids = Arc::new(SequentialIds::new());
    let events = Arc::new(Broadcaster::new());
    let handlers = Handlers {
        create_room: CreateRoom::new(rooms.clone(), ids.clone(), events.clone()),
        join_room: JoinRoom::new(rooms.clone(), ids, events.clone()),
        leave_room: LeaveRoom::new(rooms.clone(), events),
    };
    let app = router(handlers);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (addr, rooms)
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
    ClientMessage::Hello {
        protocol_version: PROTOCOL_VERSION,
    }
}

fn item(fingerprint: &str, duration_ms: u64) -> MediaItemDto {
    MediaItemDto {
        fingerprint: fingerprint.into(),
        title: "Movie".into(),
        duration_ms,
    }
}

fn create(request_id: u64, name: &str, media: Vec<MediaItemDto>) -> ClientMessage {
    ClientMessage::CreateRoom {
        request_id,
        display_name: name.into(),
        media,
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
    send(
        &mut client,
        &create(1, "  Ana  ", vec![item("sha256:abc", 5_400_000)]),
    )
    .await;
    assert_eq!(
        recv(&mut client).await,
        ServerMessage::RoomCreated {
            request_id: 1,
            member_id: 1,
            room: RoomSnapshot {
                code: "AAAAAA".into(),
                host: 1,
                revision: 0,
                members: vec![MemberDto {
                    id: 1,
                    display_name: "Ana".into()
                }],
                media: vec![item("sha256:abc", 5_400_000)],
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
    send(&mut client, &create(1, "Ana", vec![])).await;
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
        },
    )
    .await;
    expect_error(
        recv(&mut client).await,
        None,
        &ErrorCode::UnsupportedVersion,
    );
    let next = timeout(Duration::from_secs(5), client.next())
        .await
        .expect("timed out");
    assert!(
        matches!(next, None | Some(Ok(Message::Close(_)) | Err(_))),
        "{next:?}"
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
    let cases = [
        (10, create(10, "   ", vec![])),
        (11, create(11, "Ana", vec![item("a", 1), item("a", 2)])),
        (12, create(12, "Ana", vec![item("a", 0)])),
    ];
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
    send(&mut client, &create(1, "Ana", vec![])).await;
    assert!(matches!(
        recv(&mut client).await,
        ServerMessage::RoomCreated { .. }
    ));
    send(&mut client, &create(2, "Ana", vec![])).await;
    expect_error(recv(&mut client).await, Some(2), &ErrorCode::AlreadyInRoom);
    assert_eq!(rooms.len(), 1);
}

#[tokio::test]
async fn closing_deletes_the_room() {
    let (addr, rooms) = start().await;
    let mut client = ready(addr).await;
    send(&mut client, &create(1, "Ana", vec![])).await;
    assert!(matches!(
        recv(&mut client).await,
        ServerMessage::RoomCreated { .. }
    ));
    assert_eq!(rooms.len(), 1);
    client.close(None).await.unwrap();
    drop(client);
    for _ in 0..200 {
        if rooms.is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("room was not deleted after the client closed");
}

#[tokio::test]
async fn two_connections_two_rooms() {
    let (addr, rooms) = start().await;
    let mut first = ready(addr).await;
    send(&mut first, &create(1, "Ana", vec![])).await;
    let mut second = ready(addr).await;
    let ServerMessage::RoomCreated { room: a, .. } = recv(&mut first).await else {
        panic!("expected room_created");
    };
    send(&mut second, &create(1, "Bo", vec![])).await;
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
    send(&mut client, &create(1, name, vec![])).await;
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
            room: RoomSnapshot {
                code: "AAAAAA".into(),
                host: 1,
                revision: 1,
                members: vec![member(1, "Ana"), member(2, "Bo")],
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
    ana.close(None).await.unwrap();
    drop(ana);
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
    bo.close(None).await.unwrap();
    drop(bo);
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
