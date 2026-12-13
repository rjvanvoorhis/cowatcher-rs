//! Use case: a disconnected member comes back with their reconnect token.

use super::ports::{AfterUpdate, RepositoryError, RoomEvent, RoomEvents, RoomRepository};
use domain::ids::{LinkId, MemberId, ReconnectToken, RoomCode};
use domain::room::{Rejoin, Room, RoomError};

/// What the caller asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejoinRoomRequest {
    pub code: RoomCode,
    pub member: MemberId,
    pub token: ReconnectToken,
}

/// Why rejoining failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RejoinRoomError {
    #[error(transparent)]
    Room(#[from] RoomError),
    #[error(transparent)]
    Repository(#[from] RepositoryError),
}

/// Gives seats back to members who return.
pub struct RejoinRoom<R, E> {
    rooms: R,
    events: E,
}

impl<R: RoomRepository + Sync, E: RoomEvents + Sync> RejoinRoom<R, E> {
    /// Wires the use case to its ports.
    pub fn new(rooms: R, events: E) -> Self {
        RejoinRoom { rooms, events }
    }

    /// Gives `request.member`'s seat to `link` if the token matches, and
    /// subscribes them through `subscriber`. Returns the room after the
    /// rejoin (the snapshot to send).
    ///
    /// A disconnected member is announced to the others
    /// ([`RoomEvent::MemberReconnected`]); the rejoiner is subscribed after,
    /// so it isn't sent its own reconnect. If the seat was still connected,
    /// `link` takes it over: nothing is published and the new subscriber
    /// replaces the old link's.
    ///
    /// # Examples
    ///
    /// ```
    /// use app::server::create_room::{CreateRoom, CreateRoomRequest};
    /// use app::server::disconnect_member::DisconnectMember;
    /// use app::server::join_room::{JoinRoom, JoinRoomRequest};
    /// use app::server::ports::RoomEvent;
    /// use app::server::rejoin_room::{RejoinRoom, RejoinRoomRequest};
    /// use app::testing::{Delivery, InMemoryRooms, ManualClock, RecordingEvents, SequentialIds};
    /// use domain::ids::{LinkId, MemberId};
    /// use domain::member::DisplayName;
    /// use domain::room::{Presence, Revision};
    /// use domain::time::ServerInstant;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let ids = Arc::new(SequentialIds::new());
    /// let events = RecordingEvents::new();
    /// let created = CreateRoom::new(&rooms, ids.clone(), &events)
    ///     .execute(CreateRoomRequest { host_name: DisplayName::parse("Ana")?, media: vec![] }, LinkId(1), ())
    ///     .await?;
    /// let code = created.room.code().clone();
    /// let joined = JoinRoom::new(&rooms, ids, &events)
    ///     .execute(JoinRoomRequest { code: code.clone(), name: DisplayName::parse("Bo")? }, LinkId(2), ())
    ///     .await?;
    /// let clock = ManualClock::new(ServerInstant(1_000));
    /// DisconnectMember::new(&rooms, &clock, &events)
    ///     .execute(&code, joined.member, LinkId(2))
    ///     .await?;
    ///
    /// let room = RejoinRoom::new(&rooms, &events)
    ///     .execute(
    ///         RejoinRoomRequest { code: code.clone(), member: joined.member, token: joined.token },
    ///         LinkId(3),
    ///         (),
    ///     )
    ///     .await?;
    /// assert_eq!(room.revision(), Revision(3));
    /// assert_eq!(room.presence(MemberId(2)), Some(Presence::Connected));
    /// assert_eq!(events.subscribers(&code), vec![MemberId(1), MemberId(2)]);
    /// assert_eq!(
    ///     events.deliveries().last(),
    ///     Some(&Delivery {
    ///         code,
    ///         to: vec![MemberId(1)],
    ///         event: RoomEvent::MemberReconnected { member: MemberId(2), revision: Revision(3) },
    ///     }),
    /// );
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`RejoinRoomError::Repository`] if there is no such room, and
    /// [`RejoinRoomError::Room`] if the member isn't in it or the token is
    /// wrong; nothing is published or subscribed then:
    ///
    /// ```
    /// use app::server::rejoin_room::{RejoinRoom, RejoinRoomError, RejoinRoomRequest};
    /// use app::server::ports::RepositoryError;
    /// use app::testing::{InMemoryRooms, RecordingEvents};
    /// use domain::ids::{LinkId, MemberId, ReconnectToken, RoomCode};
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let events = RecordingEvents::new();
    /// let code = RoomCode::parse("K7Q2XM")?;
    /// let request = RejoinRoomRequest {
    ///     code: code.clone(),
    ///     member: MemberId(1),
    ///     token: ReconnectToken::parse("t")?,
    /// };
    /// let result = RejoinRoom::new(&rooms, &events).execute(request, LinkId(1), ()).await;
    /// assert_eq!(result, Err(RejoinRoomError::Repository(RepositoryError::NotFound(code))));
    /// # Ok(()) }
    /// ```
    pub async fn execute(
        &self,
        request: RejoinRoomRequest,
        link: LinkId,
        subscriber: E::Subscriber,
    ) -> Result<Room, RejoinRoomError> {
        let RejoinRoomRequest {
            code,
            member,
            token,
        } = request;
        let outcome = self
            .rooms
            .update(&code, |room| {
                match room.rejoin(member, &token, link) {
                    Ok(Rejoin::Reconnected { revision }) => {
                        // Publish first: the rejoiner must not receive its own reconnect.
                        self.events
                            .publish(&code, &RoomEvent::MemberReconnected { member, revision });
                        self.events.subscribe(&code, member, subscriber);
                    }
                    // Replaces the old link's subscription; others saw no change.
                    Ok(Rejoin::TookOver) => self.events.subscribe(&code, member, subscriber),
                    Err(e) => return (Err(e), AfterUpdate::Keep),
                }
                (Ok(room.clone()), AfterUpdate::Keep)
            })
            .await?;
        Ok(outcome?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::create_room::{CreateRoom, CreateRoomRequest};
    use crate::server::disconnect_member::DisconnectMember;
    use crate::server::join_room::{JoinRoom, JoinRoomRequest, JoinedRoom};
    use crate::testing::{Delivery, InMemoryRooms, ManualClock, RecordingEvents, SequentialIds};
    use domain::member::DisplayName;
    use domain::room::Revision;
    use domain::time::ServerInstant;
    use std::sync::Arc;

    /// Ana (member 1, link 1) hosts; Bo (member 2, link 2) joined.
    async fn setup() -> (InMemoryRooms, RecordingEvents, RoomCode, JoinedRoom) {
        let rooms = InMemoryRooms::new();
        let ids = Arc::new(SequentialIds::new());
        let events = RecordingEvents::new();
        let created = CreateRoom::new(&rooms, ids.clone(), &events)
            .execute(
                CreateRoomRequest {
                    host_name: DisplayName::parse("Ana").unwrap(),
                    media: vec![],
                },
                LinkId(1),
                (),
            )
            .await
            .unwrap();
        let code = created.room.code().clone();
        let joined = JoinRoom::new(&rooms, ids, &events)
            .execute(
                JoinRoomRequest {
                    code: code.clone(),
                    name: DisplayName::parse("Bo").unwrap(),
                },
                LinkId(2),
                (),
            )
            .await
            .unwrap();
        (rooms, events, code, joined)
    }

    fn request(code: &RoomCode, joined: &JoinedRoom) -> RejoinRoomRequest {
        RejoinRoomRequest {
            code: code.clone(),
            member: joined.member,
            token: joined.token.clone(),
        }
    }

    #[tokio::test]
    async fn reconnect_announces_to_others_and_subscribes() {
        let (rooms, events, code, joined) = setup().await;
        let clock = ManualClock::new(ServerInstant(1_000));
        DisconnectMember::new(&rooms, &clock, &events)
            .execute(&code, MemberId(2), LinkId(2))
            .await
            .unwrap();
        let before = rooms.get(&code).unwrap().revision();
        let seen = events.deliveries().len();
        assert_eq!(events.subscribers(&code), vec![MemberId(1)]);

        let room = RejoinRoom::new(&rooms, &events)
            .execute(request(&code, &joined), LinkId(3), ())
            .await
            .unwrap();
        assert_eq!(room.revision(), Revision(before.0 + 1));
        assert_eq!(events.subscribers(&code), vec![MemberId(1), MemberId(2)]);
        assert_eq!(
            events.deliveries()[seen..],
            [Delivery {
                code: code.clone(),
                to: vec![MemberId(1)],
                event: RoomEvent::MemberReconnected {
                    member: MemberId(2),
                    revision: Revision(before.0 + 1),
                },
            }]
        );
    }

    #[tokio::test]
    async fn took_over_publishes_nothing() {
        let (rooms, events, code, joined) = setup().await;
        let before = rooms.get(&code).unwrap().revision();
        let seen = events.deliveries().len();

        let room = RejoinRoom::new(&rooms, &events)
            .execute(request(&code, &joined), LinkId(3), ())
            .await
            .unwrap();
        assert_eq!(room.revision(), before);
        assert_eq!(events.deliveries().len(), seen);
        assert_eq!(events.subscribers(&code), vec![MemberId(1), MemberId(2)]);
    }

    #[tokio::test]
    async fn wrong_token_changes_nothing() {
        let (rooms, events, code, joined) = setup().await;
        let clock = ManualClock::new(ServerInstant(1_000));
        DisconnectMember::new(&rooms, &clock, &events)
            .execute(&code, MemberId(2), LinkId(2))
            .await
            .unwrap();
        let seen = events.deliveries().len();
        let mut bad = request(&code, &joined);
        bad.token = ReconnectToken::parse("wrong").unwrap();

        let result = RejoinRoom::new(&rooms, &events)
            .execute(bad, LinkId(3), ())
            .await;
        assert_eq!(
            result,
            Err(RejoinRoomError::Room(RoomError::WrongToken(MemberId(2))))
        );
        assert_eq!(events.deliveries().len(), seen);
        assert_eq!(events.subscribers(&code), vec![MemberId(1)]);
    }
}
