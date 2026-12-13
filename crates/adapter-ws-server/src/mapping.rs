//! Conversions between `protocol` DTOs and domain types.

use app::server::ports::RoomEvent;
use domain::chat::ChatMessage;
use domain::media::{MediaError, MediaFingerprint, MediaItem, MediaTitle};
use domain::member::Member;
use domain::playback::Phase;
use domain::room::{ActiveMedia, Presence, Room};
use domain::time::Millis;
use protocol::{
    ActiveMediaDto, ChatMessageDto, MediaItemDto, MemberDto, PlaybackDto, RoomSnapshot,
    ServerMessage,
};

pub fn media_from_dto(dto: &MediaItemDto) -> Result<MediaItem, MediaError> {
    MediaItem::new(
        MediaFingerprint::parse(&dto.fingerprint)?,
        MediaTitle::parse(&dto.title)?,
        Millis(dto.duration_ms),
    )
}

fn media_to_dto(item: &MediaItem) -> MediaItemDto {
    MediaItemDto {
        fingerprint: item.fingerprint().to_string(),
        title: item.title().to_string(),
        duration_ms: item.duration().0,
    }
}

fn member_to_dto(member: &Member) -> MemberDto {
    MemberDto {
        id: member.id.0,
        display_name: member.name.to_string(),
    }
}

/// The wire message that tells a member about `event`.
pub fn event_message(event: &RoomEvent) -> ServerMessage {
    match event {
        RoomEvent::MemberJoined { member, revision } => ServerMessage::MemberJoined {
            revision: revision.0,
            member: member_to_dto(member),
        },
        RoomEvent::MemberLeft {
            member,
            host,
            revision,
        } => ServerMessage::MemberLeft {
            revision: revision.0,
            member_id: member.0,
            host: host.0,
        },
        RoomEvent::MediaAdded { item, revision } => ServerMessage::MediaAdded {
            revision: revision.0,
            item: media_to_dto(item),
        },
        RoomEvent::PlaybackChanged { active, revision } => ServerMessage::PlaybackChanged {
            revision: revision.0,
            active: active.as_ref().map(active_to_dto),
        },
        RoomEvent::ChatPosted { message } => ServerMessage::ChatPosted {
            message: chat_to_dto(message),
        },
        RoomEvent::MemberDisconnected { member, revision } => ServerMessage::MemberDisconnected {
            revision: revision.0,
            member_id: member.0,
        },
        RoomEvent::MemberReconnected { member, revision } => ServerMessage::MemberReconnected {
            revision: revision.0,
            member_id: member.0,
        },
    }
}

fn chat_to_dto(m: &ChatMessage) -> ChatMessageDto {
    ChatMessageDto {
        seq: m.seq.0,
        author: m.author.0,
        author_name: m.author_name.to_string(),
        text: m.text.as_str().to_owned(),
        sent_at_server_ms: m.sent_at.0,
    }
}

fn active_to_dto(active: &ActiveMedia) -> ActiveMediaDto {
    ActiveMediaDto {
        fingerprint: active.fingerprint().to_string(),
        playback: match active.playback().phase() {
            Phase::Paused { at } => PlaybackDto::Paused { at_ms: at.0 },
            Phase::Playing { from, since } => PlaybackDto::Playing {
                from_ms: from.0,
                since_server_ms: since.0,
            },
        },
    }
}

pub fn snapshot(room: &Room) -> RoomSnapshot {
    RoomSnapshot {
        code: room.code().to_string(),
        host: room.host().0,
        revision: room.revision().0,
        members: room.members().map(member_to_dto).collect(),
        disconnected: room
            .members()
            .filter(|m| matches!(room.presence(m.id), Some(Presence::Disconnected { .. })))
            .map(|m| m.id.0)
            .collect(),
        media: room.media().iter().map(media_to_dto).collect(),
        active: room.active().map(active_to_dto),
        chat: room.chat().messages().map(chat_to_dto).collect(),
    }
}
