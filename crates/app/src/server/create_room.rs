//! Use case: create a room with the caller as host.

use super::ports::{AfterUpdate, IdGenerator, RepositoryError, RoomEvents, RoomRepository};
use domain::ids::MemberId;
use domain::media::MediaItem;
use domain::member::{DisplayName, Member};
use domain::room::{Room, RoomError};

/// How many room codes to try before giving up.
pub const MAX_CODE_ATTEMPTS: usize = 8;

/// What the caller asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateRoomRequest {
    pub host_name: DisplayName,
    pub media: Vec<MediaItem>,
}

/// The new room and the host's member id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedRoom {
    pub host: MemberId,
    pub room: Room,
}

/// Why a room couldn't be created.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CreateRoomError {
    #[error(transparent)]
    Room(#[from] RoomError),
    #[error("no free room code after {attempts} attempts")]
    NoFreeCode { attempts: usize },
    #[error(transparent)]
    Repository(#[from] RepositoryError),
}

/// Creates rooms.
pub struct CreateRoom<R, I, E> {
    rooms: R,
    ids: I,
    events: E,
}

impl<R: RoomRepository + Sync, I: IdGenerator + Sync, E: RoomEvents + Sync> CreateRoom<R, I, E> {
    /// Wires the use case to its ports.
    pub fn new(rooms: R, ids: I, events: E) -> Self {
        CreateRoom { rooms, ids, events }
    }

    /// Creates a room hosted by a new member, retrying with a fresh code when
    /// one is taken. The host is subscribed to the room's events through
    /// `subscriber`.
    ///
    /// # Examples
    ///
    /// ```
    /// use app::server::create_room::{CreateRoom, CreateRoomRequest};
    /// use app::testing::{InMemoryRooms, RecordingEvents, SequentialIds};
    /// use domain::ids::MemberId;
    /// use domain::member::DisplayName;
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::time::Millis;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let events = RecordingEvents::new();
    /// let use_case = CreateRoom::new(&rooms, SequentialIds::new(), &events);
    /// let item = MediaItem::new(
    ///     MediaFingerprint::parse("sha256:abc")?,
    ///     MediaTitle::parse("Movie")?,
    ///     Millis(5_400_000),
    /// )?;
    /// let created = use_case
    ///     .execute(CreateRoomRequest { host_name: DisplayName::parse("Ana")?, media: vec![item] }, ())
    ///     .await?;
    /// assert_eq!(created.room.code().as_str(), "AAAAAA");
    /// assert_eq!(created.host, MemberId(1));
    /// assert_eq!(rooms.len(), 1);
    /// assert_eq!(events.subscribers(created.room.code()), vec![MemberId(1)]);
    /// assert_eq!(events.deliveries(), vec![]);
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`CreateRoomError::Room`] if the media list is invalid (nothing is
    /// stored), [`CreateRoomError::NoFreeCode`] if every attempt hit a taken
    /// code, and [`CreateRoomError::Repository`] for other storage failures:
    ///
    /// ```
    /// use app::server::create_room::{CreateRoom, CreateRoomError, CreateRoomRequest};
    /// use app::testing::{InMemoryRooms, RecordingEvents, SequentialIds};
    /// use domain::member::DisplayName;
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::room::RoomError;
    /// use domain::time::Millis;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let events = RecordingEvents::new();
    /// let use_case = CreateRoom::new(&rooms, SequentialIds::new(), &events);
    /// let item = MediaItem::new(MediaFingerprint::parse("a")?, MediaTitle::parse("A")?, Millis(1))?;
    /// let result = use_case
    ///     .execute(CreateRoomRequest {
    ///         host_name: DisplayName::parse("Ana")?,
    ///         media: vec![item.clone(), item.clone()],
    ///     }, ())
    ///     .await;
    /// assert_eq!(
    ///     result,
    ///     Err(CreateRoomError::Room(RoomError::DuplicateMedia(item.fingerprint().clone()))),
    /// );
    /// assert!(rooms.is_empty());
    /// # Ok(()) }
    /// ```
    pub async fn execute(
        &self,
        request: CreateRoomRequest,
        subscriber: E::Subscriber,
    ) -> Result<CreatedRoom, CreateRoomError> {
        let host = Member {
            id: self.ids.member_id(),
            name: request.host_name,
        };
        let mut created_code = None;
        for _ in 0..MAX_CODE_ATTEMPTS {
            let code = self.ids.room_code();
            let room = Room::create(code.clone(), host.clone(), request.media.clone())?;
            match self.rooms.insert(room).await {
                Ok(()) => {
                    created_code = Some(code);
                    break;
                }
                Err(RepositoryError::CodeTaken(_)) => {}
                Err(other) => return Err(other.into()),
            }
        }
        let Some(code) = created_code else {
            return Err(CreateRoomError::NoFreeCode {
                attempts: MAX_CODE_ATTEMPTS,
            });
        };
        let room = self
            .rooms
            .update(&code, |room| {
                self.events.subscribe(&code, host.id, subscriber);
                (room.clone(), AfterUpdate::Keep)
            })
            .await?;
        Ok(CreatedRoom {
            host: host.id,
            room,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{InMemoryRooms, RecordingEvents, SequentialIds};
    use domain::ids::RoomCode;
    use domain::media::{MediaFingerprint, MediaTitle};
    use domain::time::Millis;

    fn request(media: Vec<MediaItem>) -> CreateRoomRequest {
        CreateRoomRequest {
            host_name: DisplayName::parse("Ana").unwrap(),
            media,
        }
    }

    fn item(fp: &str) -> MediaItem {
        MediaItem::new(
            MediaFingerprint::parse(fp).unwrap(),
            MediaTitle::parse("T").unwrap(),
            Millis(10),
        )
        .unwrap()
    }

    fn existing(code: &str) -> Room {
        let host = Member {
            id: MemberId(99),
            name: DisplayName::parse("Zed").unwrap(),
        };
        Room::create(RoomCode::parse(code).unwrap(), host, vec![]).unwrap()
    }

    #[tokio::test]
    async fn code_collision_retries() {
        let rooms = InMemoryRooms::new();
        rooms.insert(existing("AAAAAA")).await.unwrap();
        let events = RecordingEvents::new();
        let created = CreateRoom::new(&rooms, SequentialIds::new(), &events)
            .execute(request(vec![]), ())
            .await
            .unwrap();
        assert_eq!(created.room.code().as_str(), "AAAAAB");
        assert_eq!(rooms.len(), 2);
        assert_eq!(events.subscribers(created.room.code()), vec![MemberId(1)]);
        assert_eq!(events.deliveries(), vec![]);
    }

    #[tokio::test]
    async fn no_free_code() {
        let rooms = InMemoryRooms::new();
        rooms.insert(existing("K7Q2XM")).await.unwrap();
        let code = RoomCode::parse("K7Q2XM").unwrap();
        let ids = SequentialIds::with_codes(vec![code; 8]);
        let events = RecordingEvents::new();
        let result = CreateRoom::new(&rooms, ids, &events)
            .execute(request(vec![]), ())
            .await;
        assert_eq!(result, Err(CreateRoomError::NoFreeCode { attempts: 8 }));
        assert_eq!(rooms.len(), 1);
        assert_eq!(
            events.subscribers(&RoomCode::parse("K7Q2XM").unwrap()),
            vec![]
        );
    }

    #[tokio::test]
    async fn duplicate_media_stores_nothing() {
        let rooms = InMemoryRooms::new();
        let events = RecordingEvents::new();
        let result = CreateRoom::new(&rooms, SequentialIds::new(), &events)
            .execute(request(vec![item("a"), item("a")]), ())
            .await;
        assert!(matches!(
            result,
            Err(CreateRoomError::Room(RoomError::DuplicateMedia(_)))
        ));
        assert!(rooms.is_empty());
    }
}
