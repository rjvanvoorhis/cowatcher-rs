//! Use case: a disconnected member's grace ran out; remove them.

use super::ports::{
    AfterUpdate, RepositoryError, RoomEvent, RoomEvents, RoomRepository, ServerClock,
};
use domain::ids::{MemberId, RoomCode};
use domain::room::{Departure, Expiry, RoomError};

/// Why expiring failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExpireMemberError {
    #[error(transparent)]
    Room(#[from] RoomError),
    #[error(transparent)]
    Repository(#[from] RepositoryError),
}

/// Removes members whose reconnect grace ran out.
pub struct ExpireMember<R, C, E> {
    rooms: R,
    clock: C,
    events: E,
}

impl<R: RoomRepository + Sync, C: ServerClock + Sync, E: RoomEvents + Sync> ExpireMember<R, C, E> {
    /// Wires the use case to its ports.
    pub fn new(rooms: R, clock: C, events: E) -> Self {
        ExpireMember {
            rooms,
            clock,
            events,
        }
    }

    /// Removes `member` if they have been disconnected for at least
    /// `RECONNECT_GRACE`; otherwise nothing happens ([`Expiry::NotDue`]), so
    /// calling early is harmless. A removal is exactly a leave: the host
    /// passes on, the others are told ([`RoomEvent::MemberLeft`]), and the
    /// last member expiring deletes the room.
    ///
    /// # Examples
    ///
    /// ```
    /// use app::server::create_room::{CreateRoom, CreateRoomRequest};
    /// use app::server::disconnect_member::DisconnectMember;
    /// use app::server::expire_member::ExpireMember;
    /// use app::server::join_room::{JoinRoom, JoinRoomRequest};
    /// use app::testing::{InMemoryRooms, ManualClock, RecordingEvents, SequentialIds};
    /// use domain::ids::{LinkId, MemberId};
    /// use domain::member::DisplayName;
    /// use domain::room::{Departure, Expiry, RECONNECT_GRACE};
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
    /// JoinRoom::new(&rooms, ids, &events)
    ///     .execute(JoinRoomRequest { code: code.clone(), name: DisplayName::parse("Bo")? }, LinkId(2), ())
    ///     .await?;
    /// let clock = ManualClock::new(ServerInstant(1_000));
    /// DisconnectMember::new(&rooms, &clock, &events)
    ///     .execute(&code, MemberId(2), LinkId(2))
    ///     .await?;
    ///
    /// let expire = ExpireMember::new(&rooms, &clock, &events);
    /// assert_eq!(expire.execute(&code, MemberId(2)).await?, Expiry::NotDue);
    /// clock.advance(RECONNECT_GRACE);
    /// assert_eq!(expire.execute(&code, MemberId(2)).await?, Expiry::Removed(Departure::Left));
    /// assert!(!rooms.get(&code).expect("room kept").is_member(MemberId(2)));
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`ExpireMemberError::Repository`] if there is no such room, and
    /// [`ExpireMemberError::Room`] if `member` isn't in it:
    ///
    /// ```
    /// use app::server::expire_member::{ExpireMember, ExpireMemberError};
    /// use app::server::ports::RepositoryError;
    /// use app::testing::{InMemoryRooms, ManualClock, RecordingEvents};
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::time::ServerInstant;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let events = RecordingEvents::new();
    /// let clock = ManualClock::new(ServerInstant(0));
    /// let code = RoomCode::parse("K7Q2XM")?;
    /// let result = ExpireMember::new(&rooms, &clock, &events).execute(&code, MemberId(1)).await;
    /// assert_eq!(result, Err(ExpireMemberError::Repository(RepositoryError::NotFound(code))));
    /// # Ok(()) }
    /// ```
    pub async fn execute(
        &self,
        code: &RoomCode,
        member: MemberId,
    ) -> Result<Expiry, ExpireMemberError> {
        let now = self.clock.now();
        let outcome = self
            .rooms
            .update(code, |room| match room.expire(member, now) {
                Ok(Expiry::NotDue) => (Ok(Expiry::NotDue), AfterUpdate::Keep),
                Ok(outcome @ Expiry::Removed(Departure::LastMember)) => {
                    self.events.unsubscribe(code, member);
                    (Ok(outcome), AfterUpdate::Delete)
                }
                Ok(outcome @ Expiry::Removed(_)) => {
                    self.events.unsubscribe(code, member);
                    self.events.publish(
                        code,
                        &RoomEvent::MemberLeft {
                            member,
                            host: room.host(),
                            revision: room.revision(),
                        },
                    );
                    (Ok(outcome), AfterUpdate::Keep)
                }
                Err(e) => (Err(e), AfterUpdate::Keep),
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
    use crate::server::join_room::{JoinRoom, JoinRoomRequest};
    use crate::testing::{Delivery, InMemoryRooms, ManualClock, RecordingEvents, SequentialIds};
    use domain::ids::LinkId;
    use domain::member::DisplayName;
    use domain::room::{RECONNECT_GRACE, Revision};
    use domain::time::{Millis, ServerInstant};
    use std::sync::Arc;

    /// Ana (member 1) hosts; Bo (member 2) joined and then dropped.
    async fn setup() -> (InMemoryRooms, RecordingEvents, ManualClock, RoomCode) {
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
        JoinRoom::new(&rooms, ids, &events)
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
        let clock = ManualClock::new(ServerInstant(1_000));
        DisconnectMember::new(&rooms, &clock, &events)
            .execute(&code, MemberId(2), LinkId(2))
            .await
            .unwrap();
        (rooms, events, clock, code)
    }

    #[tokio::test]
    async fn one_millisecond_early_is_not_due() {
        let (rooms, events, clock, code) = setup().await;
        let seen = events.deliveries().len();
        clock.advance(Millis(RECONNECT_GRACE.0 - 1));
        let outcome = ExpireMember::new(&rooms, &clock, &events)
            .execute(&code, MemberId(2))
            .await
            .unwrap();
        assert_eq!(outcome, Expiry::NotDue);
        assert_eq!(events.deliveries().len(), seen);
        assert!(rooms.get(&code).unwrap().is_member(MemberId(2)));
    }

    #[tokio::test]
    async fn at_the_grace_the_member_is_removed() {
        let (rooms, events, clock, code) = setup().await;
        let revision = rooms.get(&code).unwrap().revision();
        let seen = events.deliveries().len();
        clock.advance(RECONNECT_GRACE);
        let outcome = ExpireMember::new(&rooms, &clock, &events)
            .execute(&code, MemberId(2))
            .await
            .unwrap();
        assert_eq!(outcome, Expiry::Removed(Departure::Left));
        assert_eq!(
            events.deliveries()[seen..],
            [Delivery {
                code: code.clone(),
                to: vec![MemberId(1)],
                event: RoomEvent::MemberLeft {
                    member: MemberId(2),
                    host: MemberId(1),
                    revision: Revision(revision.0 + 1),
                },
            }]
        );
        assert_eq!(events.subscribers(&code), vec![MemberId(1)]);
    }

    #[tokio::test]
    async fn last_member_expiring_deletes_the_room() {
        let (rooms, events, clock, code) = setup().await;
        // Bo expires first; then Ana drops and expires as the last member.
        clock.advance(RECONNECT_GRACE);
        let expire = ExpireMember::new(&rooms, &clock, &events);
        expire.execute(&code, MemberId(2)).await.unwrap();
        DisconnectMember::new(&rooms, &clock, &events)
            .execute(&code, MemberId(1), LinkId(1))
            .await
            .unwrap();
        clock.advance(RECONNECT_GRACE);
        let outcome = expire.execute(&code, MemberId(1)).await.unwrap();
        assert_eq!(outcome, Expiry::Removed(Departure::LastMember));
        assert!(rooms.is_empty());
        assert_eq!(events.subscribers(&code), vec![]);
    }
}
