//! Use case: the host picks (or clears) the room's active media item.

use super::ports::{AfterUpdate, RepositoryError, RoomEvent, RoomEvents, RoomRepository};
use domain::ids::{MemberId, RoomCode};
use domain::media::MediaFingerprint;
use domain::room::{Revision, RoomError};

/// Why selecting media failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SelectMediaError {
    #[error(transparent)]
    Room(#[from] RoomError),
    #[error(transparent)]
    Repository(#[from] RepositoryError),
}

/// Changes which media item a room is playing.
pub struct SelectMedia<R, E> {
    rooms: R,
    events: E,
}

impl<R: RoomRepository + Sync, E: RoomEvents + Sync> SelectMedia<R, E> {
    /// Wires the use case to its ports.
    pub fn new(rooms: R, events: E) -> Self {
        SelectMedia { rooms, events }
    }

    /// Makes `fingerprint` the room's active item (`None` clears it), as
    /// `by`, who must be the host. Returns the room's revision afterwards.
    /// Every member is told, unless nothing changed (selecting the item that
    /// is already active, or clearing when nothing is active).
    ///
    /// # Examples
    ///
    /// ```
    /// use app::server::add_media::AddMedia;
    /// use app::server::create_room::{CreateRoom, CreateRoomRequest};
    /// use app::server::join_room::{JoinRoom, JoinRoomRequest};
    /// use app::server::ports::RoomEvent;
    /// use app::server::select_media::SelectMedia;
    /// use app::testing::{Delivery, InMemoryRooms, RecordingEvents, SequentialIds};
    /// use domain::ids::MemberId;
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::DisplayName;
    /// use domain::playback::Phase;
    /// use domain::room::Revision;
    /// use domain::time::Millis;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let ids = Arc::new(SequentialIds::new());
    /// let events = RecordingEvents::new();
    /// let fp = MediaFingerprint::parse("a")?;
    /// let item = MediaItem::new(fp.clone(), MediaTitle::parse("A")?, Millis(90_000))?;
    /// let created = CreateRoom::new(&rooms, ids.clone(), &events)
    ///     .execute(CreateRoomRequest { host_name: DisplayName::parse("Ana")? }, domain::ids::LinkId(1), ())
    ///     .await?;
    /// let code = created.room.code().clone();
    /// AddMedia::new(&rooms, &events).execute(&code, created.host, item).await?;
    /// JoinRoom::new(&rooms, ids, &events)
    ///     .execute(JoinRoomRequest { code: code.clone(), name: DisplayName::parse("Bo")? }, domain::ids::LinkId(2), ())
    ///     .await?;
    ///
    /// let revision = SelectMedia::new(&rooms, &events)
    ///     .execute(&code, created.host, Some(fp.clone()))
    ///     .await?;
    /// assert_eq!(revision, Revision(3));
    /// let deliveries = events.deliveries();
    /// let last = deliveries.last().expect("a delivery");
    /// assert_eq!(last.to, vec![MemberId(1), MemberId(2)]);
    /// let RoomEvent::PlaybackChanged { active: Some(active), revision } = &last.event else {
    ///     panic!("expected PlaybackChanged");
    /// };
    /// assert_eq!(*revision, Revision(3));
    /// assert_eq!(active.fingerprint(), &fp);
    /// assert_eq!(active.playback().phase(), Phase::Paused { at: Millis(0) });
    /// assert_eq!(deliveries.len(), 3); // the add, the join, then the selection
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`SelectMediaError::Room`] with [`RoomError::NotHost`] for a member who
    /// isn't the host (nothing is published):
    ///
    /// ```
    /// use app::server::create_room::{CreateRoom, CreateRoomRequest};
    /// use app::server::join_room::{JoinRoom, JoinRoomRequest};
    /// use app::server::select_media::{SelectMedia, SelectMediaError};
    /// use app::testing::{InMemoryRooms, RecordingEvents, SequentialIds};
    /// use domain::ids::MemberId;
    /// use domain::member::DisplayName;
    /// use domain::room::RoomError;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let ids = Arc::new(SequentialIds::new());
    /// let events = RecordingEvents::new();
    /// let created = CreateRoom::new(&rooms, ids.clone(), &events)
    ///     .execute(CreateRoomRequest { host_name: DisplayName::parse("Ana")? }, domain::ids::LinkId(1), ())
    ///     .await?;
    /// let code = created.room.code().clone();
    /// JoinRoom::new(&rooms, ids, &events)
    ///     .execute(JoinRoomRequest { code: code.clone(), name: DisplayName::parse("Bo")? }, domain::ids::LinkId(2), ())
    ///     .await?;
    /// let before = events.deliveries().len();
    /// let result = SelectMedia::new(&rooms, &events).execute(&code, MemberId(2), None).await;
    /// assert_eq!(result, Err(SelectMediaError::Room(RoomError::NotHost(MemberId(2)))));
    /// assert_eq!(events.deliveries().len(), before);
    /// # Ok(()) }
    /// ```
    pub async fn execute(
        &self,
        code: &RoomCode,
        by: MemberId,
        fingerprint: Option<MediaFingerprint>,
    ) -> Result<Revision, SelectMediaError> {
        let outcome = self
            .rooms
            .update(code, |room| {
                let before = room.revision();
                let result = room.select_media(by, fingerprint.as_ref()).map(|()| {
                    if room.revision() != before {
                        self.events.publish(
                            code,
                            &RoomEvent::PlaybackChanged {
                                active: room.active().cloned(),
                                revision: room.revision(),
                            },
                        );
                    }
                    room.revision()
                });
                (result, AfterUpdate::Keep)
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
    use crate::testing::{InMemoryRooms, RecordingEvents, SequentialIds};
    use domain::media::{MediaItem, MediaTitle};
    use domain::member::DisplayName;
    use domain::time::Millis;

    async fn setup() -> (
        InMemoryRooms,
        RecordingEvents,
        RoomCode,
        MemberId,
        MediaFingerprint,
    ) {
        let rooms = InMemoryRooms::new();
        let events = RecordingEvents::new();
        let fp = MediaFingerprint::parse("a").unwrap();
        let item =
            MediaItem::new(fp.clone(), MediaTitle::parse("A").unwrap(), Millis(1_000)).unwrap();
        let created = CreateRoom::new(&rooms, SequentialIds::new(), &events)
            .execute(
                CreateRoomRequest {
                    host_name: DisplayName::parse("Ana").unwrap(),
                },
                domain::ids::LinkId(1),
                (),
            )
            .await
            .unwrap();
        let code = created.room.code().clone();
        AddMedia::new(&rooms, &events)
            .execute(&code, created.host, item)
            .await
            .unwrap();
        (rooms, events, code, created.host, fp)
    }

    #[tokio::test]
    async fn reselecting_active_item_is_silent() {
        let (rooms, events, code, host, fp) = setup().await;
        let use_case = SelectMedia::new(&rooms, &events);
        let first = use_case
            .execute(&code, host, Some(fp.clone()))
            .await
            .unwrap();
        let again = use_case.execute(&code, host, Some(fp)).await.unwrap();
        assert_eq!(first, again);
        assert_eq!(events.deliveries().len(), 2);
    }

    #[tokio::test]
    async fn clearing_publishes_none() {
        let (rooms, events, code, host, fp) = setup().await;
        let use_case = SelectMedia::new(&rooms, &events);
        use_case.execute(&code, host, Some(fp)).await.unwrap();
        let revision = use_case.execute(&code, host, None).await.unwrap();
        let deliveries = events.deliveries();
        assert_eq!(deliveries.len(), 3);
        assert_eq!(
            deliveries[2].event,
            RoomEvent::PlaybackChanged {
                active: None,
                revision
            }
        );
    }
}
