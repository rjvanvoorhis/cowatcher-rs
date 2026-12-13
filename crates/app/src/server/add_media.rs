//! Use case: the host adds a media item to the room's list.

use super::ports::{AfterUpdate, RepositoryError, RoomEvent, RoomEvents, RoomRepository};
use domain::ids::{MemberId, RoomCode};
use domain::media::MediaItem;
use domain::room::{Revision, RoomError};

/// Why adding media failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AddMediaError {
    #[error(transparent)]
    Room(#[from] RoomError),
    #[error(transparent)]
    Repository(#[from] RepositoryError),
}

/// Adds media items to a room.
pub struct AddMedia<R, E> {
    rooms: R,
    events: E,
}

impl<R: RoomRepository + Sync, E: RoomEvents + Sync> AddMedia<R, E> {
    /// Wires the use case to its ports.
    pub fn new(rooms: R, events: E) -> Self {
        AddMedia { rooms, events }
    }

    /// Adds `item` to the room's media as `by`, who must be the host.
    /// Returns the room's revision afterwards. Every member is told.
    ///
    /// # Examples
    ///
    /// ```
    /// use app::server::add_media::AddMedia;
    /// use app::server::create_room::{CreateRoom, CreateRoomRequest};
    /// use app::server::join_room::{JoinRoom, JoinRoomRequest};
    /// use app::server::ports::RoomEvent;
    /// use app::testing::{InMemoryRooms, RecordingEvents, SequentialIds};
    /// use domain::ids::MemberId;
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::DisplayName;
    /// use domain::room::Revision;
    /// use domain::time::Millis;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let ids = Arc::new(SequentialIds::new());
    /// let events = RecordingEvents::new();
    /// let item = MediaItem::new(MediaFingerprint::parse("a")?, MediaTitle::parse("A")?, Millis(90_000))?;
    /// let created = CreateRoom::new(&rooms, ids.clone(), &events)
    ///     .execute(CreateRoomRequest { host_name: DisplayName::parse("Ana")? }, domain::ids::LinkId(1), ())
    ///     .await?;
    /// let code = created.room.code().clone();
    /// JoinRoom::new(&rooms, ids, &events)
    ///     .execute(JoinRoomRequest { code: code.clone(), name: DisplayName::parse("Bo")? }, domain::ids::LinkId(2), ())
    ///     .await?;
    ///
    /// let revision = AddMedia::new(&rooms, &events)
    ///     .execute(&code, created.host, item.clone())
    ///     .await?;
    /// assert_eq!(revision, Revision(2));
    /// let deliveries = events.deliveries();
    /// let last = deliveries.last().expect("a delivery");
    /// assert_eq!(last.to, vec![MemberId(1), MemberId(2)]);
    /// assert_eq!(
    ///     last.event,
    ///     RoomEvent::MediaAdded { item: item.clone(), revision: Revision(2) },
    /// );
    /// let stored = rooms.get(&code).expect("stored");
    /// assert_eq!(stored.media(), std::slice::from_ref(&item));
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`AddMediaError::Room`] with [`RoomError::NotHost`] for a member who
    /// isn't the host (nothing is published), and
    /// [`AddMediaError::Repository`] for an unknown room:
    ///
    /// ```
    /// use app::server::add_media::{AddMedia, AddMediaError};
    /// use app::server::create_room::{CreateRoom, CreateRoomRequest};
    /// use app::server::join_room::{JoinRoom, JoinRoomRequest};
    /// use app::server::ports::RepositoryError;
    /// use app::testing::{InMemoryRooms, RecordingEvents, SequentialIds};
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::DisplayName;
    /// use domain::room::RoomError;
    /// use domain::time::Millis;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let ids = Arc::new(SequentialIds::new());
    /// let events = RecordingEvents::new();
    /// let item = MediaItem::new(MediaFingerprint::parse("a")?, MediaTitle::parse("A")?, Millis(1))?;
    /// let created = CreateRoom::new(&rooms, ids.clone(), &events)
    ///     .execute(CreateRoomRequest { host_name: DisplayName::parse("Ana")? }, domain::ids::LinkId(1), ())
    ///     .await?;
    /// let code = created.room.code().clone();
    /// JoinRoom::new(&rooms, ids, &events)
    ///     .execute(JoinRoomRequest { code: code.clone(), name: DisplayName::parse("Bo")? }, domain::ids::LinkId(2), ())
    ///     .await?;
    /// let use_case = AddMedia::new(&rooms, &events);
    ///
    /// let before = events.deliveries().len();
    /// let result = use_case.execute(&code, MemberId(2), item.clone()).await;
    /// assert_eq!(result, Err(AddMediaError::Room(RoomError::NotHost(MemberId(2)))));
    /// assert_eq!(events.deliveries().len(), before);
    ///
    /// let unknown = RoomCode::parse("ZZZZZZ")?;
    /// let result = use_case.execute(&unknown, MemberId(1), item).await;
    /// assert_eq!(result, Err(AddMediaError::Repository(RepositoryError::NotFound(unknown))));
    /// # Ok(()) }
    /// ```
    pub async fn execute(
        &self,
        code: &RoomCode,
        by: MemberId,
        item: MediaItem,
    ) -> Result<Revision, AddMediaError> {
        let outcome = self
            .rooms
            .update(code, |room| {
                let result = room.add_media(by, item.clone()).map(|()| {
                    self.events.publish(
                        code,
                        &RoomEvent::MediaAdded {
                            item,
                            revision: room.revision(),
                        },
                    );
                    room.revision()
                });
                (result, AfterUpdate::Keep)
            })
            .await?;
        Ok(outcome?)
    }
}
