//! Use case: a member leaves a room; the last member leaving closes it.

use super::ports::{AfterUpdate, RepositoryError, RoomRepository};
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
pub struct LeaveRoom<R> {
    rooms: R,
}

impl<R: RoomRepository + Sync> LeaveRoom<R> {
    /// Wires the use case to its port.
    pub fn new(rooms: R) -> Self {
        LeaveRoom { rooms }
    }

    /// Removes `member` from the room `code`. [`Departure::LastMember`] means
    /// the room was closed (deleted).
    ///
    /// # Examples
    ///
    /// ```
    /// use app::server::create_room::{CreateRoom, CreateRoomRequest};
    /// use app::server::leave_room::LeaveRoom;
    /// use app::testing::{InMemoryRooms, SequentialIds};
    /// use domain::member::DisplayName;
    /// use domain::room::Departure;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let created = CreateRoom::new(&rooms, SequentialIds::new())
    ///     .execute(CreateRoomRequest { host_name: DisplayName::parse("Ana")?, media: vec![] })
    ///     .await?;
    /// let departure = LeaveRoom::new(&rooms).execute(created.room.code(), created.host).await?;
    /// assert_eq!(departure, Departure::LastMember);
    /// assert!(rooms.is_empty());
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
    /// use app::testing::InMemoryRooms;
    /// use domain::ids::{MemberId, RoomCode};
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let code = RoomCode::parse("K7Q2XM")?;
    /// let result = LeaveRoom::new(&rooms).execute(&code, MemberId(1)).await;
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
                Ok(Departure::LastMember) => (Ok(Departure::LastMember), AfterUpdate::Delete),
                other => (other, AfterUpdate::Keep),
            })
            .await?;
        Ok(outcome?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::create_room::{CreateRoom, CreateRoomRequest};
    use crate::testing::{InMemoryRooms, SequentialIds};
    use domain::member::{DisplayName, Member};

    async fn create(rooms: &InMemoryRooms) -> (RoomCode, MemberId) {
        let created = CreateRoom::new(rooms, SequentialIds::new())
            .execute(CreateRoomRequest {
                host_name: DisplayName::parse("Ana").unwrap(),
                media: vec![],
            })
            .await
            .unwrap();
        (created.room.code().clone(), created.host)
    }

    #[tokio::test]
    async fn unknown_room() {
        let rooms = InMemoryRooms::new();
        let code = RoomCode::parse("K7Q2XM").unwrap();
        assert_eq!(
            LeaveRoom::new(&rooms).execute(&code, MemberId(1)).await,
            Err(LeaveRoomError::Repository(RepositoryError::NotFound(code)))
        );
    }

    #[tokio::test]
    async fn non_member_keeps_room() {
        let rooms = InMemoryRooms::new();
        let (code, _) = create(&rooms).await;
        assert_eq!(
            LeaveRoom::new(&rooms).execute(&code, MemberId(42)).await,
            Err(LeaveRoomError::Room(RoomError::NotAMember(MemberId(42))))
        );
        assert_eq!(rooms.len(), 1);
    }

    #[tokio::test]
    async fn host_leaves_with_another_member_present() {
        let rooms = InMemoryRooms::new();
        let (code, host) = create(&rooms).await;
        let bo = Member {
            id: MemberId(2),
            name: DisplayName::parse("Bo").unwrap(),
        };
        rooms
            .update(&code, |r| (r.admit(bo), AfterUpdate::Keep))
            .await
            .unwrap()
            .unwrap();
        let departure = LeaveRoom::new(&rooms).execute(&code, host).await.unwrap();
        assert_eq!(departure, Departure::HostPassed { to: MemberId(2) });
        assert_eq!(rooms.len(), 1);
    }
}
