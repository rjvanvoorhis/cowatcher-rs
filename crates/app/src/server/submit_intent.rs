//! Use case: a member plays, pauses, or seeks the room's active media.

use super::ports::{
    AfterUpdate, RepositoryError, RoomEvent, RoomEvents, RoomRepository, ServerClock,
};
use domain::ids::{MemberId, RoomCode};
use domain::playback::PlaybackIntent;
use domain::room::{Revision, RoomError};

/// Why submitting an intent failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SubmitIntentError {
    #[error(transparent)]
    Room(#[from] RoomError),
    #[error(transparent)]
    Repository(#[from] RepositoryError),
}

/// Applies playback intents to rooms, in the order they arrive.
pub struct SubmitIntent<R, C, E> {
    rooms: R,
    clock: C,
    events: E,
}

impl<R: RoomRepository + Sync, C: ServerClock + Sync, E: RoomEvents + Sync> SubmitIntent<R, C, E> {
    /// Wires the use case to its ports.
    pub fn new(rooms: R, clock: C, events: E) -> Self {
        SubmitIntent {
            rooms,
            clock,
            events,
        }
    }

    /// Applies `intent` from `by` to the room's active item, stamped with the
    /// server clock (read inside the room update, so stamps follow apply
    /// order). Returns the room's revision after the intent (unchanged for a
    /// no-op). Every member, the requester included, is told unless nothing
    /// changed.
    ///
    /// # Examples
    ///
    /// ```
    /// use app::server::add_media::AddMedia;
    /// use app::server::create_room::{CreateRoom, CreateRoomRequest};
    /// use app::server::join_room::{JoinRoom, JoinRoomRequest};
    /// use app::server::ports::RoomEvent;
    /// use app::server::select_media::SelectMedia;
    /// use app::server::submit_intent::SubmitIntent;
    /// use app::testing::{InMemoryRooms, ManualClock, RecordingEvents, SequentialIds};
    /// use domain::ids::MemberId;
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::DisplayName;
    /// use domain::playback::{Phase, PlaybackIntent};
    /// use domain::room::Revision;
    /// use domain::time::{Millis, ServerInstant};
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let ids = Arc::new(SequentialIds::new());
    /// let events = RecordingEvents::new();
    /// let clock = ManualClock::new(ServerInstant(50_000));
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
    /// SelectMedia::new(&rooms, &events).execute(&code, created.host, Some(fp)).await?;
    ///
    /// let revision = SubmitIntent::new(&rooms, &clock, &events)
    ///     .execute(&code, MemberId(2), PlaybackIntent::Play)
    ///     .await?;
    /// assert_eq!(revision, Revision(4));
    /// let deliveries = events.deliveries();
    /// let last = deliveries.last().expect("a delivery");
    /// assert_eq!(last.to, vec![MemberId(1), MemberId(2)]);
    /// let RoomEvent::PlaybackChanged { active: Some(active), revision } = &last.event else {
    ///     panic!("expected PlaybackChanged");
    /// };
    /// assert_eq!(*revision, Revision(4));
    /// assert_eq!(
    ///     active.playback().phase(),
    ///     Phase::Playing { from: Millis(0), since: ServerInstant(50_000) },
    /// );
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`SubmitIntentError::Room`] with [`RoomError::NoActiveMedia`] when
    /// nothing is selected (nothing is published):
    ///
    /// ```
    /// use app::server::create_room::{CreateRoom, CreateRoomRequest};
    /// use app::server::submit_intent::{SubmitIntent, SubmitIntentError};
    /// use app::testing::{InMemoryRooms, ManualClock, RecordingEvents, SequentialIds};
    /// use domain::member::DisplayName;
    /// use domain::playback::PlaybackIntent;
    /// use domain::room::RoomError;
    /// use domain::time::ServerInstant;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let events = RecordingEvents::new();
    /// let clock = ManualClock::new(ServerInstant(0));
    /// let created = CreateRoom::new(&rooms, SequentialIds::new(), &events)
    ///     .execute(CreateRoomRequest { host_name: DisplayName::parse("Ana")? }, domain::ids::LinkId(1), ())
    ///     .await?;
    /// let result = SubmitIntent::new(&rooms, &clock, &events)
    ///     .execute(created.room.code(), created.host, PlaybackIntent::Play)
    ///     .await;
    /// assert_eq!(result, Err(SubmitIntentError::Room(RoomError::NoActiveMedia)));
    /// assert_eq!(events.deliveries(), vec![]);
    /// # Ok(()) }
    /// ```
    pub async fn execute(
        &self,
        code: &RoomCode,
        by: MemberId,
        intent: PlaybackIntent,
    ) -> Result<Revision, SubmitIntentError> {
        let outcome = self
            .rooms
            .update(code, |room| {
                let before = room.revision();
                let result = room.apply(by, intent, self.clock.now()).map(|()| {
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
    use crate::server::join_room::{JoinRoom, JoinRoomRequest};
    use crate::server::select_media::SelectMedia;
    use crate::testing::{InMemoryRooms, ManualClock, RecordingEvents, SequentialIds};
    use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    use domain::member::DisplayName;
    use domain::time::{Millis, ServerInstant};
    use std::sync::Arc;

    async fn setup() -> (InMemoryRooms, RecordingEvents, ManualClock, RoomCode) {
        let rooms = InMemoryRooms::new();
        let ids = Arc::new(SequentialIds::new());
        let events = RecordingEvents::new();
        let fp = MediaFingerprint::parse("a").unwrap();
        let item =
            MediaItem::new(fp.clone(), MediaTitle::parse("A").unwrap(), Millis(1_000)).unwrap();
        let created = CreateRoom::new(&rooms, ids.clone(), &events)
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
        SelectMedia::new(&rooms, &events)
            .execute(&code, created.host, Some(fp))
            .await
            .unwrap();
        (rooms, events, ManualClock::new(ServerInstant(10)), code)
    }

    #[tokio::test]
    async fn noop_returns_same_revision_without_delivery() {
        let (rooms, events, clock, code) = setup().await;
        let before = events.deliveries().len();
        let revision = SubmitIntent::new(&rooms, &clock, &events)
            .execute(&code, MemberId(1), PlaybackIntent::Pause)
            .await
            .unwrap();
        assert_eq!(revision, rooms.get(&code).unwrap().revision());
        assert_eq!(events.deliveries().len(), before);
    }

    #[tokio::test]
    async fn unknown_room() {
        let (rooms, events, clock, _) = setup().await;
        let other = RoomCode::parse("K7Q2XM").unwrap();
        assert_eq!(
            SubmitIntent::new(&rooms, &clock, &events)
                .execute(&other, MemberId(1), PlaybackIntent::Play)
                .await,
            Err(SubmitIntentError::Repository(RepositoryError::NotFound(
                other
            )))
        );
    }

    #[tokio::test]
    async fn stranger_is_refused() {
        let (rooms, events, clock, code) = setup().await;
        assert_eq!(
            SubmitIntent::new(&rooms, &clock, &events)
                .execute(&code, MemberId(42), PlaybackIntent::Play)
                .await,
            Err(SubmitIntentError::Room(RoomError::NotAMember(MemberId(42))))
        );
    }
}
