//! End-to-end tests over a real socket.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers outside #[test] fns; a panic is the failure report"
)]

use adapter_ws_server::{Handlers, router};
use app::server::create_room::CreateRoom;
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
    let handlers = Handlers {
        create_room: CreateRoom::new(rooms.clone(), SequentialIds::new()),
        leave_room: LeaveRoom::new(rooms.clone()),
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
