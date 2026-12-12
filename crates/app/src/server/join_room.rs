//! Use case: join an existing room by code.

use super::ports::{
    AfterUpdate, IdGenerator, RepositoryError, RoomEvent, RoomEvents, RoomRepository,
};
use domain::ids::{MemberId, RoomCode};
use domain::member::{DisplayName, Member};
use domain::room::{Room, RoomError};

/// What the caller asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRoomRequest {
    pub code: RoomCode,
    pub name: DisplayName,
}

/// The room as it is after the join, and the joiner's member id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinedRoom {
    pub member: MemberId,
    pub room: Room,
}

/// Why joining failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum JoinRoomError {
    #[error(transparent)]
    Room(#[from] RoomError),
    #[error(transparent)]
    Repository(#[from] RepositoryError),
}

/// Admits new members to rooms.
pub struct JoinRoom<R, I, E> {
    rooms: R,
    ids: I,
    events: E,
}

impl<R: RoomRepository + Sync, I: IdGenerator + Sync, E: RoomEvents + Sync> JoinRoom<R, I, E> {
    /// Wires the use case to its ports.
    pub fn new(rooms: R, ids: I, events: E) -> Self {
        JoinRoom { rooms, ids, events }
    }

    /// Admits a new member to the room `request.code`, tells the existing
    /// members, and subscribes the newcomer through `subscriber`. The
    /// newcomer is not sent its own join.
    ///
    /// # Examples
    ///
    /// ```
    /// use app::server::create_room::{CreateRoom, CreateRoomRequest};
    /// use app::server::join_room::{JoinRoom, JoinRoomRequest};
    /// use app::server::ports::RoomEvent;
    /// use app::testing::{Delivery, InMemoryRooms, RecordingEvents, SequentialIds};
    /// use domain::ids::MemberId;
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::Revision;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let ids = Arc::new(SequentialIds::new());
    /// let events = RecordingEvents::new();
    /// let created = CreateRoom::new(&rooms, ids.clone(), &events)
    ///     .execute(CreateRoomRequest { host_name: DisplayName::parse("Ana")?, media: vec![] }, ())
    ///     .await?;
    /// let code = created.room.code().clone();
    /// let bo = DisplayName::parse("Bo")?;
    /// let joined = JoinRoom::new(&rooms, ids, &events)
    ///     .execute(JoinRoomRequest { code: code.clone(), name: bo.clone() }, ())
    ///     .await?;
    /// assert_eq!(joined.member, MemberId(2));
    /// assert_eq!(joined.room.members().len(), 2);
    /// assert_eq!(joined.room.revision(), Revision(1));
    /// assert_eq!(events.subscribers(&code), vec![MemberId(1), MemberId(2)]);
    /// assert_eq!(
    ///     events.deliveries(),
    ///     vec![Delivery {
    ///         code,
    ///         to: vec![MemberId(1)],
    ///         event: RoomEvent::MemberJoined {
    ///             member: Member { id: MemberId(2), name: bo },
    ///             revision: Revision(1),
    ///         },
    ///     }],
    /// );
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`JoinRoomError::Repository`] if there is no such room, and
    /// [`JoinRoomError::Room`] if the room refuses the member (for example
    /// when it is full); nothing is published or subscribed then:
    ///
    /// ```
    /// use app::server::join_room::{JoinRoom, JoinRoomError, JoinRoomRequest};
    /// use app::server::ports::RepositoryError;
    /// use app::testing::{InMemoryRooms, RecordingEvents, SequentialIds};
    /// use domain::ids::RoomCode;
    /// use domain::member::DisplayName;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let events = RecordingEvents::new();
    /// let code = RoomCode::parse("K7Q2XM")?;
    /// let result = JoinRoom::new(&rooms, SequentialIds::new(), &events)
    ///     .execute(JoinRoomRequest { code: code.clone(), name: DisplayName::parse("Bo")? }, ())
    ///     .await;
    /// assert_eq!(result, Err(JoinRoomError::Repository(RepositoryError::NotFound(code))));
    /// # Ok(()) }
    /// ```
    pub async fn execute(
        &self,
        request: JoinRoomRequest,
        subscriber: E::Subscriber,
    ) -> Result<JoinedRoom, JoinRoomError> {
        let member = Member {
            id: self.ids.member_id(),
            name: request.name,
        };
        let id = member.id;
        let code = request.code;
        let outcome = self
            .rooms
            .update(&code, |room| match room.admit(member.clone()) {
                Ok(()) => {
                    // Publish first: the joiner must not receive its own join.
                    self.events.publish(
                        &code,
                        &RoomEvent::MemberJoined {
                            member,
                            revision: room.revision(),
                        },
                    );
                    self.events.subscribe(&code, id, subscriber);
                    (Ok(room.clone()), AfterUpdate::Keep)
                }
                Err(e) => (Err(e), AfterUpdate::Keep),
            })
            .await?;
        Ok(JoinedRoom {
            member: id,
            room: outcome?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::create_room::{CreateRoom, CreateRoomRequest};
    use crate::testing::{InMemoryRooms, RecordingEvents, SequentialIds};
    use domain::room::MAX_MEMBERS;
    use std::sync::Arc;

    #[tokio::test]
    async fn full_room_refuses_without_side_effects() {
        let rooms = InMemoryRooms::new();
        let ids = Arc::new(SequentialIds::new());
        let events = RecordingEvents::new();
        let created = CreateRoom::new(&rooms, ids.clone(), &events)
            .execute(
                CreateRoomRequest {
                    host_name: DisplayName::parse("Ana").unwrap(),
                    media: vec![],
                },
                (),
            )
            .await
            .unwrap();
        let code = created.room.code().clone();
        let join = JoinRoom::new(&rooms, ids, &events);
        let request = || JoinRoomRequest {
            code: code.clone(),
            name: DisplayName::parse("Bo").unwrap(),
        };
        for _ in 1..MAX_MEMBERS {
            join.execute(request(), ()).await.unwrap();
        }
        let deliveries = events.deliveries().len();
        let subscribers = events.subscribers(&code);
        assert_eq!(subscribers.len(), MAX_MEMBERS);

        let result = join.execute(request(), ()).await;
        assert_eq!(
            result,
            Err(JoinRoomError::Room(RoomError::RoomFull {
                max: MAX_MEMBERS
            }))
        );
        assert_eq!(events.deliveries().len(), deliveries);
        assert_eq!(events.subscribers(&code), subscribers);
    }
}
