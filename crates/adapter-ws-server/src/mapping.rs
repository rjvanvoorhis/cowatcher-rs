//! Conversions between `protocol` DTOs and domain types.

use domain::media::{MediaError, MediaFingerprint, MediaItem, MediaTitle};
use domain::playback::Phase;
use domain::room::Room;
use domain::time::Millis;
use protocol::{
    ActiveMediaDto, ChatMessageDto, MediaItemDto, MemberDto, PlaybackDto, RoomSnapshot,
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

pub fn snapshot(room: &Room) -> RoomSnapshot {
    RoomSnapshot {
        code: room.code().to_string(),
        host: room.host().0,
        revision: room.revision().0,
        members: room
            .members()
            .iter()
            .map(|m| MemberDto {
                id: m.id.0,
                display_name: m.name.to_string(),
            })
            .collect(),
        media: room.media().iter().map(media_to_dto).collect(),
        active: room.active().map(|a| ActiveMediaDto {
            fingerprint: a.fingerprint().to_string(),
            playback: match a.playback().phase() {
                Phase::Paused { at } => PlaybackDto::Paused { at_ms: at.0 },
                Phase::Playing { from, since } => PlaybackDto::Playing {
                    from_ms: from.0,
                    since_server_ms: since.0,
                },
            },
        }),
        chat: room
            .chat()
            .messages()
            .map(|m| ChatMessageDto {
                seq: m.seq.0,
                author: m.author.0,
                author_name: m.author_name.to_string(),
                text: m.text.as_str().to_owned(),
                sent_at_server_ms: m.sent_at.0,
            })
            .collect(),
    }
}
