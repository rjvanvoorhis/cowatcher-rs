//! Pure mapping between `protocol` DTOs and domain types.

use app::client::ports::RejectReason;
use domain::chat::{ChatError, ChatMessage, ChatSeq, ChatText};
use domain::ids::{MemberId, RoomCode, RoomCodeError};
use domain::media::{MediaError, MediaFingerprint, MediaItem, MediaTitle};
use domain::member::{DisplayName, Member, MemberError};
use domain::playback::{PlaybackError, PlaybackIntent, PlaybackState};
use domain::room::{ActiveMedia, Revision};
use domain::time::{LocalInstant, Millis, ServerInstant};
use domain::view::RoomViewParts;
use protocol::{
    ActiveMediaDto, ChatMessageDto, ClientMessage, ErrorCode, MediaItemDto, MemberDto, PlaybackDto,
    RoomSnapshot,
};

/// A request on its way out, before it gets a request id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outgoing {
    CreateRoom {
        name: DisplayName,
    },
    AddMedia(MediaItem),
    JoinRoom {
        code: RoomCode,
        name: DisplayName,
    },
    Intent(PlaybackIntent),
    SelectMedia(Option<MediaFingerprint>),
    Chat(ChatText),
    Ping(LocalInstant),
    /// Give up the seat at once (sent as the connection closes).
    Leave,
}

/// Why a server message could not be turned into domain values.
#[derive(Debug, thiserror::Error)]
pub(crate) enum MappingError {
    #[error(transparent)]
    Code(#[from] RoomCodeError),
    #[error(transparent)]
    Member(#[from] MemberError),
    #[error(transparent)]
    Media(#[from] MediaError),
    #[error(transparent)]
    Playback(#[from] PlaybackError),
    #[error(transparent)]
    Chat(#[from] ChatError),
    #[error("active item {0} is not in the room's media")]
    UnknownActive(MediaFingerprint),
}

/// Builds the wire message for `outgoing` with the given request id.
pub(crate) fn client_message(request_id: u64, outgoing: Outgoing) -> ClientMessage {
    match outgoing {
        Outgoing::CreateRoom { name } => ClientMessage::CreateRoom {
            request_id,
            display_name: name.as_str().to_owned(),
        },
        Outgoing::AddMedia(item) => ClientMessage::AddMedia {
            request_id,
            item: media_to_dto(&item),
        },
        Outgoing::JoinRoom { code, name } => ClientMessage::JoinRoom {
            request_id,
            code: code.as_str().to_owned(),
            display_name: name.as_str().to_owned(),
        },
        Outgoing::Intent(PlaybackIntent::Play) => ClientMessage::Play { request_id },
        Outgoing::Intent(PlaybackIntent::Pause) => ClientMessage::Pause { request_id },
        Outgoing::Intent(PlaybackIntent::Seek(Millis(position_ms))) => ClientMessage::Seek {
            request_id,
            position_ms,
        },
        Outgoing::SelectMedia(fingerprint) => ClientMessage::SelectMedia {
            request_id,
            fingerprint: fingerprint.map(|f| f.as_str().to_owned()),
        },
        Outgoing::Chat(text) => ClientMessage::SendChat {
            request_id,
            text: text.as_str().to_owned(),
        },
        Outgoing::Ping(LocalInstant(client_sent_ms)) => ClientMessage::TimePing {
            request_id,
            client_sent_ms,
        },
        Outgoing::Leave => ClientMessage::LeaveRoom { request_id },
    }
}

/// Maps a protocol error code to the port's reject reason.
pub(crate) fn reject_reason(code: &ErrorCode) -> RejectReason {
    match code {
        ErrorCode::RoomNotFound => RejectReason::RoomNotFound,
        ErrorCode::RoomFull => RejectReason::RoomFull,
        ErrorCode::NotHost => RejectReason::NotHost,
        ErrorCode::NoActiveMedia => RejectReason::NoActiveMedia,
        ErrorCode::InvalidRequest => RejectReason::Invalid,
        ErrorCode::UnsupportedVersion
        | ErrorCode::WrongPassphrase
        | ErrorCode::HelloRequired
        | ErrorCode::MalformedMessage
        | ErrorCode::AlreadyInRoom
        | ErrorCode::NotInRoom
        // plan 017 gives rejoining its own reason
        | ErrorCode::CannotRejoin
        | ErrorCode::Internal => RejectReason::Internal,
    }
}

pub(crate) fn member(dto: &MemberDto) -> Result<Member, MappingError> {
    Ok(Member {
        id: MemberId(dto.id),
        name: DisplayName::parse(&dto.display_name)?,
    })
}

/// Maps the active item; its duration comes from the room's media list.
pub(crate) fn active(
    dto: &ActiveMediaDto,
    media: &[MediaItem],
) -> Result<ActiveMedia, MappingError> {
    let fingerprint = MediaFingerprint::parse(&dto.fingerprint)?;
    let item = media
        .iter()
        .find(|i| *i.fingerprint() == fingerprint)
        .ok_or_else(|| MappingError::UnknownActive(fingerprint.clone()))?;
    let playback = match dto.playback {
        PlaybackDto::Paused { at_ms } => PlaybackState::paused(Millis(at_ms), item.duration())?,
        PlaybackDto::Playing {
            from_ms,
            since_server_ms,
        } => PlaybackState::playing(
            Millis(from_ms),
            ServerInstant(since_server_ms),
            item.duration(),
        )?,
    };
    Ok(ActiveMedia::new(item.fingerprint().clone(), playback))
}

fn media_to_dto(item: &MediaItem) -> MediaItemDto {
    MediaItemDto {
        fingerprint: item.fingerprint().to_string(),
        title: item.title().to_string(),
        duration_ms: item.duration().0,
    }
}

pub(crate) fn media_item(dto: &MediaItemDto) -> Result<MediaItem, MappingError> {
    Ok(MediaItem::new(
        MediaFingerprint::parse(&dto.fingerprint)?,
        MediaTitle::parse(&dto.title)?,
        Millis(dto.duration_ms),
    )?)
}

pub(crate) fn chat_message(dto: &ChatMessageDto) -> Result<ChatMessage, MappingError> {
    Ok(ChatMessage {
        seq: ChatSeq(dto.seq),
        author: MemberId(dto.author),
        author_name: DisplayName::parse(&dto.author_name)?,
        text: ChatText::parse(&dto.text)?,
        sent_at: ServerInstant(dto.sent_at_server_ms),
    })
}

/// Maps a snapshot, chat history included.
pub(crate) fn view_parts(me: u64, room: &RoomSnapshot) -> Result<RoomViewParts, MappingError> {
    let media = room
        .media
        .iter()
        .map(media_item)
        .collect::<Result<Vec<_>, _>>()?;
    let active = room
        .active
        .as_ref()
        .map(|a| active(a, &media))
        .transpose()?;
    let members = room
        .members
        .iter()
        .map(member)
        .collect::<Result<Vec<_>, _>>()?;
    let chat = room
        .chat
        .iter()
        .map(chat_message)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(RoomViewParts {
        code: RoomCode::parse(&room.code)?,
        me: MemberId(me),
        host: MemberId(room.host),
        revision: Revision(room.revision),
        members,
        disconnected: room.disconnected.iter().copied().map(MemberId).collect(),
        media,
        active,
        chat,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::ChatMessageDto;

    fn fp(s: &str) -> MediaFingerprint {
        MediaFingerprint::parse(s).unwrap()
    }

    fn film() -> MediaItem {
        MediaItem::new(
            fp("film"),
            MediaTitle::parse("Film").unwrap(),
            Millis(5_400_000),
        )
        .unwrap()
    }

    fn film_dto() -> MediaItemDto {
        MediaItemDto {
            fingerprint: "film".into(),
            title: "Film".into(),
            duration_ms: 5_400_000,
        }
    }

    fn name(s: &str) -> DisplayName {
        DisplayName::parse(s).unwrap()
    }

    #[test]
    fn reject_reason_table() {
        let table = [
            (ErrorCode::UnsupportedVersion, RejectReason::Internal),
            (ErrorCode::WrongPassphrase, RejectReason::Internal),
            (ErrorCode::HelloRequired, RejectReason::Internal),
            (ErrorCode::MalformedMessage, RejectReason::Internal),
            (ErrorCode::InvalidRequest, RejectReason::Invalid),
            (ErrorCode::AlreadyInRoom, RejectReason::Internal),
            (ErrorCode::RoomNotFound, RejectReason::RoomNotFound),
            (ErrorCode::RoomFull, RejectReason::RoomFull),
            (ErrorCode::NotInRoom, RejectReason::Internal),
            (ErrorCode::NotHost, RejectReason::NotHost),
            (ErrorCode::NoActiveMedia, RejectReason::NoActiveMedia),
            (ErrorCode::Internal, RejectReason::Internal),
        ];
        for (code, expected) in table {
            assert_eq!(reject_reason(&code), expected, "{code:?}");
        }
    }

    #[test]
    fn client_message_table() {
        let table = [
            (
                Outgoing::CreateRoom { name: name("Ana") },
                ClientMessage::CreateRoom {
                    request_id: 7,
                    display_name: "Ana".into(),
                },
            ),
            (
                Outgoing::AddMedia(film()),
                ClientMessage::AddMedia {
                    request_id: 7,
                    item: film_dto(),
                },
            ),
            (
                Outgoing::JoinRoom {
                    code: RoomCode::parse("K7Q2XM").unwrap(),
                    name: name("Bo"),
                },
                ClientMessage::JoinRoom {
                    request_id: 7,
                    code: "K7Q2XM".into(),
                    display_name: "Bo".into(),
                },
            ),
            (
                Outgoing::Intent(PlaybackIntent::Play),
                ClientMessage::Play { request_id: 7 },
            ),
            (
                Outgoing::Intent(PlaybackIntent::Pause),
                ClientMessage::Pause { request_id: 7 },
            ),
            (
                Outgoing::Intent(PlaybackIntent::Seek(Millis(60_000))),
                ClientMessage::Seek {
                    request_id: 7,
                    position_ms: 60_000,
                },
            ),
            (
                Outgoing::SelectMedia(Some(fp("film"))),
                ClientMessage::SelectMedia {
                    request_id: 7,
                    fingerprint: Some("film".into()),
                },
            ),
            (
                Outgoing::SelectMedia(None),
                ClientMessage::SelectMedia {
                    request_id: 7,
                    fingerprint: None,
                },
            ),
            (
                Outgoing::Chat(ChatText::parse("hi").unwrap()),
                ClientMessage::SendChat {
                    request_id: 7,
                    text: "hi".into(),
                },
            ),
            (
                Outgoing::Ping(LocalInstant(1_000)),
                ClientMessage::TimePing {
                    request_id: 7,
                    client_sent_ms: 1_000,
                },
            ),
            (Outgoing::Leave, ClientMessage::LeaveRoom { request_id: 7 }),
        ];
        for (outgoing, expected) in table {
            assert_eq!(
                client_message(7, outgoing.clone()),
                expected,
                "{outgoing:?}"
            );
        }
    }

    #[test]
    fn view_parts_maps_snapshot() {
        let room = RoomSnapshot {
            code: "K7Q2XM".into(),
            host: 1,
            revision: 3,
            members: vec![
                MemberDto {
                    id: 1,
                    display_name: "Ana".into(),
                },
                MemberDto {
                    id: 2,
                    display_name: "Bo".into(),
                },
            ],
            disconnected: vec![2],
            media: vec![film_dto()],
            active: Some(ActiveMediaDto {
                fingerprint: "film".into(),
                playback: PlaybackDto::Playing {
                    from_ms: 1_000,
                    since_server_ms: 50_000,
                },
            }),
            chat: vec![ChatMessageDto {
                seq: 1,
                author: 1,
                author_name: "Ana".into(),
                text: "hi".into(),
                sent_at_server_ms: 49_000,
            }],
        };
        let expected = RoomViewParts {
            code: RoomCode::parse("K7Q2XM").unwrap(),
            me: MemberId(2),
            host: MemberId(1),
            revision: Revision(3),
            members: vec![
                Member {
                    id: MemberId(1),
                    name: name("Ana"),
                },
                Member {
                    id: MemberId(2),
                    name: name("Bo"),
                },
            ],
            disconnected: vec![MemberId(2)],
            media: vec![film()],
            active: Some(ActiveMedia::new(
                fp("film"),
                PlaybackState::playing(Millis(1_000), ServerInstant(50_000), Millis(5_400_000))
                    .unwrap(),
            )),
            chat: vec![ChatMessage {
                seq: ChatSeq(1),
                author: MemberId(1),
                author_name: name("Ana"),
                text: ChatText::parse("hi").unwrap(),
                sent_at: ServerInstant(49_000),
            }],
        };
        assert_eq!(view_parts(2, &room).unwrap(), expected);
    }

    #[test]
    fn chat_message_with_blank_text_is_an_error() {
        let dto = ChatMessageDto {
            seq: 1,
            author: 1,
            author_name: "Ana".into(),
            text: String::new(),
            sent_at_server_ms: 0,
        };
        assert!(matches!(chat_message(&dto), Err(MappingError::Chat(_))));
    }

    #[test]
    fn active_not_in_media() {
        let dto = ActiveMediaDto {
            fingerprint: "other".into(),
            playback: PlaybackDto::Paused { at_ms: 0 },
        };
        match active(&dto, &[film()]) {
            Err(MappingError::UnknownActive(f)) => assert_eq!(f, fp("other")),
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn active_past_end() {
        let dto = ActiveMediaDto {
            fingerprint: "film".into(),
            playback: PlaybackDto::Paused { at_ms: 5_400_001 },
        };
        assert!(matches!(
            active(&dto, &[film()]),
            Err(MappingError::Playback(PlaybackError::PastEnd { .. }))
        ));
    }

    #[test]
    fn member_bad_name() {
        let dto = MemberDto {
            id: 1,
            display_name: String::new(),
        };
        assert!(matches!(member(&dto), Err(MappingError::Member(_))));
    }
}
