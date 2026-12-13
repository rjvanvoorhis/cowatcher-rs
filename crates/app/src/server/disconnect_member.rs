//! Use case: a member's connection dropped; they keep their seat for a while.

use super::ports::{
    AfterUpdate, RepositoryError, RoomEvent, RoomEvents, RoomRepository, ServerClock,
};
use domain::ids::{LinkId, MemberId, RoomCode};
use domain::room::{Disconnect, RoomError};

/// Why disconnecting failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DisconnectMemberError {
    #[error(transparent)]
    Room(#[from] RoomError),
    #[error(transparent)]
    Repository(#[from] RepositoryError),
}

/// Marks members disconnected, keeping their seats.
pub struct DisconnectMember<R, C, E> {
    rooms: R,
    clock: C,
    events: E,
}

impl<R: RoomRepository + Sync, C: ServerClock + Sync, E: RoomEvents + Sync>
    DisconnectMember<R, C, E>
{
    /// Wires the use case to its ports.
    pub fn new(rooms: R, clock: C, events: E) -> Self {
        DisconnectMember {
            rooms,
            clock,
            events,
        }
    }

    /// Marks `member` disconnected if `link` still holds their seat. The
    /// member is unsubscribed and the others are told
    /// ([`RoomEvent::MemberDisconnected`]), followed by
    /// [`RoomEvent::PlaybackChanged`] if the room was playing and so paused.
    /// A stale `link` (a newer link took the seat over) changes and publishes
    /// nothing, and the newer link stays subscribed.
    ///
    /// # Examples
    ///
    /// ```
    /// use app::server::create_room::{CreateRoom, CreateRoomRequest};
    /// use app::server::disconnect_member::DisconnectMember;
    /// use app::server::join_room::{JoinRoom, JoinRoomRequest};
    /// use app::server::ports::RoomEvent;
    /// use app::testing::{Delivery, InMemoryRooms, ManualClock, RecordingEvents, SequentialIds};
    /// use domain::ids::{LinkId, MemberId};
    /// use domain::member::DisplayName;
    /// use domain::room::{Disconnect, Revision};
    /// use domain::time::ServerInstant;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let ids = Arc::new(SequentialIds::new());
    /// let events = RecordingEvents::new();
    /// let created = CreateRoom::new(&rooms, ids.clone(), &events)
    ///     .execute(CreateRoomRequest { host_name: DisplayName::parse("Ana")? }, LinkId(1), ())
    ///     .await?;
    /// let code = created.room.code().clone();
    /// JoinRoom::new(&rooms, ids, &events)
    ///     .execute(JoinRoomRequest { code: code.clone(), name: DisplayName::parse("Bo")? }, LinkId(2), ())
    ///     .await?;
    ///
    /// let clock = ManualClock::new(ServerInstant(1_000));
    /// let outcome = DisconnectMember::new(&rooms, &clock, &events)
    ///     .execute(&code, MemberId(2), LinkId(2))
    ///     .await?;
    /// assert_eq!(outcome, Disconnect::Disconnected { revision: Revision(2), paused: None });
    /// assert_eq!(events.subscribers(&code), vec![MemberId(1)]);
    /// assert_eq!(
    ///     events.deliveries().last(),
    ///     Some(&Delivery {
    ///         code,
    ///         to: vec![MemberId(1)],
    ///         event: RoomEvent::MemberDisconnected { member: MemberId(2), revision: Revision(2) },
    ///     }),
    /// );
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`DisconnectMemberError::Repository`] if there is no such room, and
    /// [`DisconnectMemberError::Room`] if `member` isn't in it:
    ///
    /// ```
    /// use app::server::disconnect_member::{DisconnectMember, DisconnectMemberError};
    /// use app::server::ports::RepositoryError;
    /// use app::testing::{InMemoryRooms, ManualClock, RecordingEvents};
    /// use domain::ids::{LinkId, MemberId, RoomCode};
    /// use domain::time::ServerInstant;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let events = RecordingEvents::new();
    /// let clock = ManualClock::new(ServerInstant(0));
    /// let code = RoomCode::parse("K7Q2XM")?;
    /// let result = DisconnectMember::new(&rooms, &clock, &events)
    ///     .execute(&code, MemberId(1), LinkId(1))
    ///     .await;
    /// assert_eq!(result, Err(DisconnectMemberError::Repository(RepositoryError::NotFound(code))));
    /// # Ok(()) }
    /// ```
    pub async fn execute(
        &self,
        code: &RoomCode,
        member: MemberId,
        link: LinkId,
    ) -> Result<Disconnect, DisconnectMemberError> {
        let outcome = self
            .rooms
            .update(code, |room| {
                match room.disconnect(member, link, self.clock.now()) {
                    Ok(outcome @ Disconnect::Disconnected { revision, paused }) => {
                        self.events.unsubscribe(code, member);
                        self.events
                            .publish(code, &RoomEvent::MemberDisconnected { member, revision });
                        if let Some(revision) = paused {
                            self.events.publish(
                                code,
                                &RoomEvent::PlaybackChanged {
                                    active: room.active().cloned(),
                                    revision,
                                },
                            );
                        }
                        (Ok(outcome), AfterUpdate::Keep)
                    }
                    // The newer link stays subscribed.
                    Ok(Disconnect::Stale) => (Ok(Disconnect::Stale), AfterUpdate::Keep),
                    Err(e) => (Err(e), AfterUpdate::Keep),
                }
            })
            .await?;
        Ok(outcome?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::add_media::AddMedia;
    use crate::server::create_room::{CreateRoom, CreateRoomRequest};
    use crate::server::join_room::{JoinRoom, JoinRoomRequest};
    use crate::server::select_media::SelectMedia;
    use crate::server::submit_intent::SubmitIntent;
    use crate::testing::{Delivery, InMemoryRooms, ManualClock, RecordingEvents, SequentialIds};
    use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    use domain::member::DisplayName;
    use domain::playback::{Phase, PlaybackIntent};
    use domain::room::Revision;
    use domain::time::{Millis, ServerInstant};
    use std::sync::Arc;

    /// Ana (member 1, link 1) hosts; Bo (member 2, link 2) and Cy (member 3,
    /// link 3) joined. The room has one item, selected.
    async fn setup() -> (InMemoryRooms, RecordingEvents, ManualClock, RoomCode) {
        let rooms = InMemoryRooms::new();
        let ids = Arc::new(SequentialIds::new());
        let events = RecordingEvents::new();
        let fp = MediaFingerprint::parse("a").unwrap();
        let item =
            MediaItem::new(fp.clone(), MediaTitle::parse("A").unwrap(), Millis(100_000)).unwrap();
        let created = CreateRoom::new(&rooms, ids.clone(), &events)
            .execute(
                CreateRoomRequest {
                    host_name: DisplayName::parse("Ana").unwrap(),
                },
                LinkId(1),
                (),
            )
            .await
            .unwrap();
        let code = created.room.code().clone();
        AddMedia::new(&rooms, &events)
            .execute(&code, created.host, item)
            .await
            .unwrap();
        for (name, link) in [("Bo", 2), ("Cy", 3)] {
            JoinRoom::new(&rooms, ids.clone(), &events)
                .execute(
                    JoinRoomRequest {
                        code: code.clone(),
                        name: DisplayName::parse(name).unwrap(),
                    },
                    LinkId(link),
                    (),
                )
                .await
                .unwrap();
        }
        SelectMedia::new(&rooms, &events)
            .execute(&code, created.host, Some(fp))
            .await
            .unwrap();
        (rooms, events, ManualClock::new(ServerInstant(1_000)), code)
    }

    #[tokio::test]
    async fn while_playing_publishes_disconnect_then_pause() {
        let (rooms, events, clock, code) = setup().await;
        SubmitIntent::new(&rooms, &clock, &events)
            .execute(&code, MemberId(1), PlaybackIntent::Play)
            .await
            .unwrap();
        clock.advance(Millis(4_000));
        let before = rooms.get(&code).unwrap().revision();
        let seen = events.deliveries().len();

        let outcome = DisconnectMember::new(&rooms, &clock, &events)
            .execute(&code, MemberId(2), LinkId(2))
            .await
            .unwrap();
        assert_eq!(
            outcome,
            Disconnect::Disconnected {
                revision: Revision(before.0 + 1),
                paused: Some(Revision(before.0 + 2)),
            }
        );
        let room = rooms.get(&code).unwrap();
        assert_eq!(
            room.active().unwrap().playback().phase(),
            Phase::Paused { at: Millis(4_000) }
        );
        assert_eq!(events.subscribers(&code), vec![MemberId(1), MemberId(3)]);
        let deliveries = events.deliveries();
        assert_eq!(
            deliveries[seen..],
            [
                Delivery {
                    code: code.clone(),
                    to: vec![MemberId(1), MemberId(3)],
                    event: RoomEvent::MemberDisconnected {
                        member: MemberId(2),
                        revision: Revision(before.0 + 1),
                    },
                },
                Delivery {
                    code: code.clone(),
                    to: vec![MemberId(1), MemberId(3)],
                    event: RoomEvent::PlaybackChanged {
                        active: room.active().cloned(),
                        revision: Revision(before.0 + 2),
                    },
                },
            ]
        );
    }

    #[tokio::test]
    async fn while_paused_publishes_only_the_disconnect() {
        let (rooms, events, clock, code) = setup().await;
        let before = rooms.get(&code).unwrap().revision();
        let seen = events.deliveries().len();

        let outcome = DisconnectMember::new(&rooms, &clock, &events)
            .execute(&code, MemberId(3), LinkId(3))
            .await
            .unwrap();
        assert_eq!(
            outcome,
            Disconnect::Disconnected {
                revision: Revision(before.0 + 1),
                paused: None,
            }
        );
        assert_eq!(
            events.deliveries()[seen..],
            [Delivery {
                code: code.clone(),
                to: vec![MemberId(1), MemberId(2)],
                event: RoomEvent::MemberDisconnected {
                    member: MemberId(3),
                    revision: Revision(before.0 + 1),
                },
            }]
        );
    }

    #[tokio::test]
    async fn stale_link_does_nothing() {
        let (rooms, events, clock, code) = setup().await;
        let room_before = rooms.get(&code).unwrap();
        let seen = events.deliveries().len();
        let subscribers = events.subscribers(&code);

        let outcome = DisconnectMember::new(&rooms, &clock, &events)
            .execute(&code, MemberId(2), LinkId(99))
            .await
            .unwrap();
        assert_eq!(outcome, Disconnect::Stale);
        assert_eq!(events.deliveries().len(), seen);
        assert_eq!(events.subscribers(&code), subscribers);
        assert_eq!(rooms.get(&code).unwrap(), room_before);
    }

    #[tokio::test]
    async fn unknown_room() {
        let rooms = InMemoryRooms::new();
        let events = RecordingEvents::new();
        let clock = ManualClock::new(ServerInstant(0));
        let code = RoomCode::parse("K7Q2XM").unwrap();
        assert_eq!(
            DisconnectMember::new(&rooms, &clock, &events)
                .execute(&code, MemberId(1), LinkId(1))
                .await,
            Err(DisconnectMemberError::Repository(
                RepositoryError::NotFound(code)
            ))
        );
    }
}
