//! The wire contract between the server and client WebSocket adapters: JSON
//! messages as serde types. Data only; adapters map these to and from domain
//! types.

use serde::{Deserialize, Serialize};

/// The protocol version both sides must agree on in `hello`/`welcome`.
///
/// Bump it only for incompatible changes; see the `wire-protocol` skill's
/// compatibility rules.
pub const PROTOCOL_VERSION: u32 = 1;

/// Messages a client sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    Hello {
        protocol_version: u32,
        /// The server's passphrase; `null` or absent when the client has none.
        #[serde(default)]
        passphrase: Option<String>,
    },
    CreateRoom {
        request_id: u64,
        display_name: String,
    },
    JoinRoom {
        request_id: u64,
        code: String,
        display_name: String,
    },
    /// Host only: add an item to the room's media. Answered with `accepted`,
    /// then `media_added` goes to every member.
    AddMedia {
        request_id: u64,
        item: MediaItemDto,
    },
    /// `fingerprint: null` clears the active item.
    SelectMedia {
        request_id: u64,
        fingerprint: Option<String>,
    },
    Play {
        request_id: u64,
    },
    Pause {
        request_id: u64,
    },
    Seek {
        request_id: u64,
        position_ms: u64,
    },
    /// Time-sync ping; the pong echoes `client_sent_ms`.
    TimePing {
        request_id: u64,
        client_sent_ms: u64,
    },
    /// A chat message; the server trims and checks it.
    SendChat {
        request_id: u64,
        text: String,
    },
    /// Take back a held seat after a dropped connection. Valid only when
    /// the connection is ready (after `hello`, not in a room). Answered with
    /// `room_joined` (same member id and token) or an `error`
    /// (`cannot_rejoin`, `room_not_found`, `invalid_request`).
    RejoinRoom {
        request_id: u64,
        code: String,
        member_id: u64,
        /// The `reconnect_token` from `room_created`/`room_joined`. Secret; never log it.
        token: String,
    },
    /// Leave the room at once, without holding the seat. Valid only when in
    /// a room. Answered with `left`.
    LeaveRoom {
        request_id: u64,
    },
}

/// Messages the server sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    Welcome {
        protocol_version: u32,
    },
    RoomCreated {
        request_id: u64,
        member_id: u64,
        room: RoomSnapshot,
        /// Secret; send it back in `rejoin_room`; never log it.
        reconnect_token: String,
    },
    /// Answers `join_room`, and also a successful `rejoin_room`.
    RoomJoined {
        request_id: u64,
        member_id: u64,
        room: RoomSnapshot,
        /// Secret; send it back in `rejoin_room`; never log it.
        reconnect_token: String,
    },
    MemberJoined {
        revision: u64,
        member: MemberDto,
    },
    MemberLeft {
        revision: u64,
        member_id: u64,
        host: u64,
    },
    /// Broadcast: a member's connection dropped and their seat is held.
    MemberDisconnected {
        revision: u64,
        member_id: u64,
    },
    /// Broadcast: a member with a held seat rejoined.
    MemberReconnected {
        revision: u64,
        member_id: u64,
    },
    /// Reply to `leave_room`.
    Left {
        request_id: u64,
    },
    Accepted {
        request_id: u64,
        revision: u64,
    },
    /// Broadcast: the host added a media item. Goes to every member, the
    /// requester included, after its `accepted`.
    MediaAdded {
        revision: u64,
        item: MediaItemDto,
    },
    PlaybackChanged {
        revision: u64,
        active: Option<ActiveMediaDto>,
    },
    /// A chat message, broadcast to every member (the sender included).
    ChatPosted {
        message: ChatMessageDto,
    },
    TimePong {
        request_id: u64,
        client_sent_ms: u64,
        server_ms: u64,
    },
    Error {
        request_id: Option<u64>,
        code: ErrorCode,
        message: String,
    },
}

/// Machine-readable reason in an `error` message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    UnsupportedVersion,
    WrongPassphrase,
    HelloRequired,
    MalformedMessage,
    InvalidRequest,
    AlreadyInRoom,
    RoomNotFound,
    RoomFull,
    NotInRoom,
    NotHost,
    NoActiveMedia,
    /// The seat is gone (expired or left) or the token is wrong.
    CannotRejoin,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaItemDto {
    pub fingerprint: String,
    pub title: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberDto {
    pub id: u64,
    pub display_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomSnapshot {
    pub code: String,
    pub host: u64,
    pub revision: u64,
    pub members: Vec<MemberDto>,
    /// Ids of members whose connection is down, in join order.
    pub disconnected: Vec<u64>,
    pub media: Vec<MediaItemDto>,
    pub active: Option<ActiveMediaDto>,
    pub chat: Vec<ChatMessageDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveMediaDto {
    pub fingerprint: String,
    pub playback: PlaybackDto,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PlaybackDto {
    Paused { at_ms: u64 },
    Playing { from_ms: u64, since_server_ms: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessageDto {
    pub seq: u64,
    pub author: u64,
    pub author_name: String,
    pub text: String,
    pub sent_at_server_ms: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::DeserializeOwned;

    fn assert_wire<T>(value: &T, json: &str)
    where
        T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        assert_eq!(serde_json::to_string(value).unwrap(), json);
        assert_eq!(&serde_json::from_str::<T>(json).unwrap(), value);
    }

    fn item() -> MediaItemDto {
        MediaItemDto {
            fingerprint: "sha256:abc".into(),
            title: "Movie".into(),
            duration_ms: 5_400_000,
        }
    }

    #[test]
    fn hello() {
        assert_wire(
            &ClientMessage::Hello {
                protocol_version: 1,
                passphrase: Some("open sesame".into()),
            },
            r#"{"type":"hello","protocol_version":1,"passphrase":"open sesame"}"#,
        );
        assert_wire(
            &ClientMessage::Hello {
                protocol_version: 1,
                passphrase: None,
            },
            r#"{"type":"hello","protocol_version":1,"passphrase":null}"#,
        );
    }

    #[test]
    fn hello_without_passphrase_parses() {
        assert_eq!(
            serde_json::from_str::<ClientMessage>(r#"{"type":"hello","protocol_version":1}"#)
                .unwrap(),
            ClientMessage::Hello {
                protocol_version: 1,
                passphrase: None,
            }
        );
    }

    #[test]
    fn wrong_passphrase_error() {
        assert_wire(
            &ServerMessage::Error {
                request_id: None,
                code: ErrorCode::WrongPassphrase,
                message: "m".into(),
            },
            r#"{"type":"error","request_id":null,"code":"wrong_passphrase","message":"m"}"#,
        );
    }

    #[test]
    fn create_room() {
        assert_wire(
            &ClientMessage::CreateRoom {
                request_id: 7,
                display_name: "Ana".into(),
            },
            r#"{"type":"create_room","request_id":7,"display_name":"Ana"}"#,
        );
    }

    #[test]
    fn add_media() {
        assert_wire(
            &ClientMessage::AddMedia {
                request_id: 8,
                item: item(),
            },
            r#"{"type":"add_media","request_id":8,"item":{"fingerprint":"sha256:abc","title":"Movie","duration_ms":5400000}}"#,
        );
    }

    #[test]
    fn welcome() {
        assert_wire(
            &ServerMessage::Welcome {
                protocol_version: 1,
            },
            r#"{"type":"welcome","protocol_version":1}"#,
        );
    }

    fn snapshot() -> RoomSnapshot {
        RoomSnapshot {
            code: "K7Q2XM".into(),
            host: 1,
            revision: 0,
            members: vec![MemberDto {
                id: 1,
                display_name: "Ana".into(),
            }],
            disconnected: vec![2],
            media: vec![item()],
            active: Some(ActiveMediaDto {
                fingerprint: "sha256:abc".into(),
                playback: PlaybackDto::Playing {
                    from_ms: 1000,
                    since_server_ms: 50000,
                },
            }),
            chat: vec![ChatMessageDto {
                seq: 1,
                author: 1,
                author_name: "Ana".into(),
                text: "hi".into(),
                sent_at_server_ms: 49000,
            }],
        }
    }

    #[test]
    fn room_created() {
        assert_wire(
            &ServerMessage::RoomCreated {
                request_id: 7,
                member_id: 1,
                room: snapshot(),
                reconnect_token: "tok".into(),
            },
            r#"{"type":"room_created","request_id":7,"member_id":1,"room":{"code":"K7Q2XM","host":1,"revision":0,"members":[{"id":1,"display_name":"Ana"}],"disconnected":[2],"media":[{"fingerprint":"sha256:abc","title":"Movie","duration_ms":5400000}],"active":{"fingerprint":"sha256:abc","playback":{"state":"playing","from_ms":1000,"since_server_ms":50000}},"chat":[{"seq":1,"author":1,"author_name":"Ana","text":"hi","sent_at_server_ms":49000}]},"reconnect_token":"tok"}"#,
        );
    }

    #[test]
    fn join_room() {
        assert_wire(
            &ClientMessage::JoinRoom {
                request_id: 3,
                code: "K7Q2XM".into(),
                display_name: "Bo".into(),
            },
            r#"{"type":"join_room","request_id":3,"code":"K7Q2XM","display_name":"Bo"}"#,
        );
    }

    #[test]
    fn room_joined() {
        assert_wire(
            &ServerMessage::RoomJoined {
                request_id: 3,
                member_id: 2,
                room: snapshot(),
                reconnect_token: "tok".into(),
            },
            r#"{"type":"room_joined","request_id":3,"member_id":2,"room":{"code":"K7Q2XM","host":1,"revision":0,"members":[{"id":1,"display_name":"Ana"}],"disconnected":[2],"media":[{"fingerprint":"sha256:abc","title":"Movie","duration_ms":5400000}],"active":{"fingerprint":"sha256:abc","playback":{"state":"playing","from_ms":1000,"since_server_ms":50000}},"chat":[{"seq":1,"author":1,"author_name":"Ana","text":"hi","sent_at_server_ms":49000}]},"reconnect_token":"tok"}"#,
        );
    }

    #[test]
    fn member_joined() {
        assert_wire(
            &ServerMessage::MemberJoined {
                revision: 1,
                member: MemberDto {
                    id: 2,
                    display_name: "Bo".into(),
                },
            },
            r#"{"type":"member_joined","revision":1,"member":{"id":2,"display_name":"Bo"}}"#,
        );
    }

    #[test]
    fn member_left() {
        assert_wire(
            &ServerMessage::MemberLeft {
                revision: 2,
                member_id: 1,
                host: 2,
            },
            r#"{"type":"member_left","revision":2,"member_id":1,"host":2}"#,
        );
    }

    #[test]
    fn rejoin_and_leave() {
        assert_wire(
            &ClientMessage::RejoinRoom {
                request_id: 11,
                code: "K7Q2XM".into(),
                member_id: 2,
                token: "tok".into(),
            },
            r#"{"type":"rejoin_room","request_id":11,"code":"K7Q2XM","member_id":2,"token":"tok"}"#,
        );
        assert_wire(
            &ClientMessage::LeaveRoom { request_id: 12 },
            r#"{"type":"leave_room","request_id":12}"#,
        );
        assert_wire(
            &ServerMessage::Left { request_id: 12 },
            r#"{"type":"left","request_id":12}"#,
        );
    }

    #[test]
    fn presence_broadcasts() {
        assert_wire(
            &ServerMessage::MemberDisconnected {
                revision: 3,
                member_id: 2,
            },
            r#"{"type":"member_disconnected","revision":3,"member_id":2}"#,
        );
        assert_wire(
            &ServerMessage::MemberReconnected {
                revision: 4,
                member_id: 2,
            },
            r#"{"type":"member_reconnected","revision":4,"member_id":2}"#,
        );
    }

    #[test]
    fn cannot_rejoin_error() {
        assert_wire(
            &ServerMessage::Error {
                request_id: Some(11),
                code: ErrorCode::CannotRejoin,
                message: "m".into(),
            },
            r#"{"type":"error","request_id":11,"code":"cannot_rejoin","message":"m"}"#,
        );
    }

    #[test]
    fn new_error_codes() {
        assert_wire(
            &ServerMessage::Error {
                request_id: Some(3),
                code: ErrorCode::RoomNotFound,
                message: "no such room".into(),
            },
            r#"{"type":"error","request_id":3,"code":"room_not_found","message":"no such room"}"#,
        );
        assert_wire(
            &ServerMessage::Error {
                request_id: Some(3),
                code: ErrorCode::RoomFull,
                message: "room is full".into(),
            },
            r#"{"type":"error","request_id":3,"code":"room_full","message":"room is full"}"#,
        );
    }

    #[test]
    fn active_media_paused() {
        assert_wire(
            &ActiveMediaDto {
                fingerprint: "sha256:abc".into(),
                playback: PlaybackDto::Paused { at_ms: 0 },
            },
            r#"{"fingerprint":"sha256:abc","playback":{"state":"paused","at_ms":0}}"#,
        );
    }

    #[test]
    fn error() {
        assert_wire(
            &ServerMessage::Error {
                request_id: None,
                code: ErrorCode::HelloRequired,
                message: "send hello first".into(),
            },
            r#"{"type":"error","request_id":null,"code":"hello_required","message":"send hello first"}"#,
        );
    }

    #[test]
    fn select_media() {
        assert_wire(
            &ClientMessage::SelectMedia {
                request_id: 4,
                fingerprint: Some("sha256:abc".into()),
            },
            r#"{"type":"select_media","request_id":4,"fingerprint":"sha256:abc"}"#,
        );
        assert_wire(
            &ClientMessage::SelectMedia {
                request_id: 5,
                fingerprint: None,
            },
            r#"{"type":"select_media","request_id":5,"fingerprint":null}"#,
        );
    }

    #[test]
    fn play_pause_seek() {
        assert_wire(
            &ClientMessage::Play { request_id: 6 },
            r#"{"type":"play","request_id":6}"#,
        );
        assert_wire(
            &ClientMessage::Pause { request_id: 7 },
            r#"{"type":"pause","request_id":7}"#,
        );
        assert_wire(
            &ClientMessage::Seek {
                request_id: 8,
                position_ms: 60_000,
            },
            r#"{"type":"seek","request_id":8,"position_ms":60000}"#,
        );
    }

    #[test]
    fn time_ping_and_pong() {
        assert_wire(
            &ClientMessage::TimePing {
                request_id: 9,
                client_sent_ms: 1_000,
            },
            r#"{"type":"time_ping","request_id":9,"client_sent_ms":1000}"#,
        );
        assert_wire(
            &ServerMessage::TimePong {
                request_id: 9,
                client_sent_ms: 1_000,
                server_ms: 50_120,
            },
            r#"{"type":"time_pong","request_id":9,"client_sent_ms":1000,"server_ms":50120}"#,
        );
    }

    #[test]
    fn send_chat() {
        assert_wire(
            &ClientMessage::SendChat {
                request_id: 10,
                text: "hi\nthere".into(),
            },
            r#"{"type":"send_chat","request_id":10,"text":"hi\nthere"}"#,
        );
    }

    #[test]
    fn chat_posted() {
        assert_wire(
            &ServerMessage::ChatPosted {
                message: ChatMessageDto {
                    seq: 1,
                    author: 1,
                    author_name: "Ana".into(),
                    text: "hi".into(),
                    sent_at_server_ms: 49_000,
                },
            },
            r#"{"type":"chat_posted","message":{"seq":1,"author":1,"author_name":"Ana","text":"hi","sent_at_server_ms":49000}}"#,
        );
    }

    #[test]
    fn accepted() {
        assert_wire(
            &ServerMessage::Accepted {
                request_id: 6,
                revision: 4,
            },
            r#"{"type":"accepted","request_id":6,"revision":4}"#,
        );
    }

    #[test]
    fn media_added() {
        assert_wire(
            &ServerMessage::MediaAdded {
                revision: 1,
                item: item(),
            },
            r#"{"type":"media_added","revision":1,"item":{"fingerprint":"sha256:abc","title":"Movie","duration_ms":5400000}}"#,
        );
    }

    #[test]
    fn playback_changed() {
        assert_wire(
            &ServerMessage::PlaybackChanged {
                revision: 4,
                active: Some(ActiveMediaDto {
                    fingerprint: "sha256:abc".into(),
                    playback: PlaybackDto::Playing {
                        from_ms: 0,
                        since_server_ms: 51_234,
                    },
                }),
            },
            r#"{"type":"playback_changed","revision":4,"active":{"fingerprint":"sha256:abc","playback":{"state":"playing","from_ms":0,"since_server_ms":51234}}}"#,
        );
        assert_wire(
            &ServerMessage::PlaybackChanged {
                revision: 5,
                active: None,
            },
            r#"{"type":"playback_changed","revision":5,"active":null}"#,
        );
    }

    #[test]
    fn playback_error_codes() {
        for (code, wire) in [
            (ErrorCode::NotInRoom, "not_in_room"),
            (ErrorCode::NotHost, "not_host"),
            (ErrorCode::NoActiveMedia, "no_active_media"),
        ] {
            assert_wire(
                &ServerMessage::Error {
                    request_id: Some(1),
                    code,
                    message: "m".into(),
                },
                &format!(r#"{{"type":"error","request_id":1,"code":"{wire}","message":"m"}}"#),
            );
        }
    }

    #[test]
    fn rejects_unknown_type_and_missing_field() {
        assert!(serde_json::from_str::<ClientMessage>(r#"{"type":"nope"}"#).is_err());
        assert!(serde_json::from_str::<ClientMessage>(r#"{"type":"hello"}"#).is_err());
    }
}
