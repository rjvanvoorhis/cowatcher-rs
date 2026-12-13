//! Use case: a member leaves a room; the last member leaving closes it.

use super::ports::{AfterUpdate, RepositoryError, RoomEvent, RoomEvents, RoomRepository};
use domain::ids::{MemberId, RoomCode};
use domain::room::{Departure, RoomError};

/// Why leaving failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LeaveRoomError {
    #[error(transparent)]
    Room(#[from] RoomError),
    #[error(transparent)]
    Repository(#[from] RepositoryError),
}

/// Removes members from rooms.
pub struct LeaveRoom<R, E> {
    rooms: R,
    events: E,
}

impl<R: RoomRepository + Sync, E: RoomEvents + Sync> LeaveRoom<R, E> {
    /// Wires the use case to its ports.
    pub fn new(rooms: R, events: E) -> Self {
        LeaveRoom { rooms, events }
    }

    /// Removes `member` from the room `code`. [`Departure::LastMember`] means
    /// the room was closed (deleted). Otherwise the remaining members are
    /// told; the leaver is unsubscribed first and so isn't sent its own
    /// departure.
    ///
    /// # Examples
    ///
    /// ```
    /// use app::server::create_room::{CreateRoom, CreateRoomRequest};
    /// use app::server::leave_room::LeaveRoom;
    /// use app::testing::{InMemoryRooms, RecordingEvents, SequentialIds};
    /// use domain::member::DisplayName;
    /// use domain::room::Departure;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let events = RecordingEvents::new();
    /// let created = CreateRoom::new(&rooms, SequentialIds::new(), &events)
    ///     .execute(CreateRoomRequest { host_name: DisplayName::parse("Ana")?, media: vec![] }, domain::ids::LinkId(1), ())
    ///     .await?;
    /// let departure = LeaveRoom::new(&rooms, &events)
    ///     .execute(created.room.code(), created.host)
    ///     .await?;
    /// assert_eq!(departure, Departure::LastMember);
    /// assert!(rooms.is_empty());
    /// assert_eq!(events.subscribers(created.room.code()), vec![]);
    /// assert_eq!(events.deliveries(), vec![]);
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`LeaveRoomError::Repository`] if there is no such room, and
    /// [`LeaveRoomError::Room`] if `member` isn't in it (the room is kept):
    ///
    /// ```
    /// use app::server::leave_room::{LeaveRoom, LeaveRoomError};
    /// use app::server::ports::RepositoryError;
    /// use app::testing::{InMemoryRooms, RecordingEvents};
    /// use domain::ids::{MemberId, RoomCode};
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let events = RecordingEvents::new();
    /// let code = RoomCode::parse("K7Q2XM")?;
    /// let result = LeaveRoom::new(&rooms, &events).execute(&code, MemberId(1)).await;
    /// assert_eq!(result, Err(LeaveRoomError::Repository(RepositoryError::NotFound(code))));
    /// # Ok(()) }
    /// ```
    pub async fn execute(
        &self,
        code: &RoomCode,
        member: MemberId,
    ) -> Result<Departure, LeaveRoomError> {
        let outcome = self
            .rooms
            .update(code, |room| match room.remove_member(member) {
                Ok(Departure::LastMember) => {
                    self.events.unsubscribe(code, member);
                    (Ok(Departure::LastMember), AfterUpdate::Delete)
                }
                Ok(departure) => {
                    self.events.unsubscribe(code, member);
                    self.events.publish(
                        code,
                        &RoomEvent::MemberLeft {
                            member,
                            host: room.host(),
                            revision: room.revision(),
                        },
                    );
                    (Ok(departure), AfterUpdate::Keep)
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
    use crate::server::join_room::{JoinRoom, JoinRoomRequest};
    use crate::testing::{Delivery, InMemoryRooms, RecordingEvents, SequentialIds};
    use domain::member::DisplayName;
    use domain::room::Revision;
    use std::sync::Arc;

    async fn create(
        rooms: &InMemoryRooms,
        events: &RecordingEvents,
        ids: Arc<SequentialIds>,
    ) -> (RoomCode, MemberId) {
        let created = CreateRoom::new(rooms, ids, events)
            .execute(
                CreateRoomRequest {
                    host_name: DisplayName::parse("Ana").unwrap(),
                    media: vec![],
                },
                domain::ids::LinkId(1),
                (),
            )
            .await
            .unwrap();
        (created.room.code().clone(), created.host)
    }

    #[tokio::test]
    async fn unknown_room() {
        let rooms = InMemoryRooms::new();
        let events = RecordingEvents::new();
        let code = RoomCode::parse("K7Q2XM").unwrap();
        assert_eq!(
            LeaveRoom::new(&rooms, &events)
                .execute(&code, MemberId(1))
                .await,
            Err(LeaveRoomError::Repository(RepositoryError::NotFound(code)))
        );
    }

    #[tokio::test]
    async fn non_member_keeps_room() {
        let rooms = InMemoryRooms::new();
        let events = RecordingEvents::new();
        let (code, _) = create(&rooms, &events, Arc::new(SequentialIds::new())).await;
        assert_eq!(
            LeaveRoom::new(&rooms, &events)
                .execute(&code, MemberId(42))
                .await,
            Err(LeaveRoomError::Room(RoomError::NotAMember(MemberId(42))))
        );
        assert_eq!(rooms.len(), 1);
        assert_eq!(events.deliveries(), vec![]);
        assert_eq!(events.subscribers(&code), vec![MemberId(1)]);
    }

    #[tokio::test]
    async fn host_leaves_with_another_member_present() {
        let rooms = InMemoryRooms::new();
        let events = RecordingEvents::new();
        let ids = Arc::new(SequentialIds::new());
        let (code, host) = create(&rooms, &events, ids.clone()).await;
        JoinRoom::new(&rooms, ids, &events)
            .execute(
                JoinRoomRequest {
                    code: code.clone(),
                    name: DisplayName::parse("Bo").unwrap(),
                },
                domain::ids::LinkId(2),
                (),
            )
            .await
            .unwrap();
        let departure = LeaveRoom::new(&rooms, &events)
            .execute(&code, host)
            .await
            .unwrap();
        assert_eq!(departure, Departure::HostPassed { to: MemberId(2) });
        assert_eq!(rooms.len(), 1);
        assert_eq!(events.subscribers(&code), vec![MemberId(2)]);
        let deliveries = events.deliveries();
        assert_eq!(
            deliveries.last(),
            Some(&Delivery {
                code,
                to: vec![MemberId(2)],
                event: RoomEvent::MemberLeft {
                    member: MemberId(1),
                    host: MemberId(2),
                    revision: Revision(2),
                },
            })
        );
        assert_eq!(deliveries.len(), 2);
    }

    #[tokio::test]
    async fn last_member_closes_room_without_delivery() {
        let rooms = InMemoryRooms::new();
        let events = RecordingEvents::new();
        let (code, host) = create(&rooms, &events, Arc::new(SequentialIds::new())).await;
        let departure = LeaveRoom::new(&rooms, &events)
            .execute(&code, host)
            .await
            .unwrap();
        assert_eq!(departure, Departure::LastMember);
        assert!(rooms.is_empty());
        assert_eq!(events.subscribers(&code), vec![]);
        assert_eq!(events.deliveries(), vec![]);
    }
}
