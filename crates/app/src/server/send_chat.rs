//! Use case: a member posts a chat message to the room.

use super::ports::{
    AfterUpdate, RepositoryError, RoomEvent, RoomEvents, RoomRepository, ServerClock,
};
use domain::chat::ChatText;
use domain::ids::{MemberId, RoomCode};
use domain::room::{Revision, RoomError};

/// Why sending a chat message failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SendChatError {
    #[error(transparent)]
    Room(#[from] RoomError),
    #[error(transparent)]
    Repository(#[from] RepositoryError),
}

/// Posts chat messages to rooms, in the order they arrive.
pub struct SendChat<R, C, E> {
    rooms: R,
    clock: C,
    events: E,
}

impl<R: RoomRepository + Sync, C: ServerClock + Sync, E: RoomEvents + Sync> SendChat<R, C, E> {
    /// Wires the use case to its ports.
    pub fn new(rooms: R, clock: C, events: E) -> Self {
        SendChat {
            rooms,
            clock,
            events,
        }
    }

    /// Posts `text` from `by`, stamped with the server clock (read inside the
    /// update), and tells every member, the sender included. Returns the
    /// room's revision, which chat leaves unchanged (for the `accepted`
    /// reply).
    ///
    /// # Examples
    ///
    /// ```
    /// use app::server::create_room::{CreateRoom, CreateRoomRequest};
    /// use app::server::join_room::{JoinRoom, JoinRoomRequest};
    /// use app::server::ports::RoomEvent;
    /// use app::server::send_chat::SendChat;
    /// use app::testing::{InMemoryRooms, ManualClock, RecordingEvents, SequentialIds};
    /// use domain::chat::{ChatSeq, ChatText};
    /// use domain::ids::MemberId;
    /// use domain::member::DisplayName;
    /// use domain::room::Revision;
    /// use domain::time::ServerInstant;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let ids = Arc::new(SequentialIds::new());
    /// let events = RecordingEvents::new();
    /// let clock = ManualClock::new(ServerInstant(50_000));
    /// let created = CreateRoom::new(&rooms, ids.clone(), &events)
    ///     .execute(CreateRoomRequest { host_name: DisplayName::parse("Ana")?, media: vec![] }, domain::ids::LinkId(1), ())
    ///     .await?;
    /// let code = created.room.code().clone();
    /// JoinRoom::new(&rooms, ids, &events)
    ///     .execute(JoinRoomRequest { code: code.clone(), name: DisplayName::parse("Bo")? }, domain::ids::LinkId(2), ())
    ///     .await?;
    ///
    /// let revision = SendChat::new(&rooms, &clock, &events)
    ///     .execute(&code, MemberId(2), ChatText::parse("hi")?)
    ///     .await?;
    /// assert_eq!(revision, Revision(1));
    /// let deliveries = events.deliveries();
    /// let last = deliveries.last().expect("a delivery");
    /// assert_eq!(last.to, vec![MemberId(1), MemberId(2)]);
    /// let RoomEvent::ChatPosted { message } = &last.event else {
    ///     panic!("expected ChatPosted");
    /// };
    /// assert_eq!(message.seq, ChatSeq(1));
    /// assert_eq!(message.author, MemberId(2));
    /// assert_eq!(message.author_name.as_str(), "Bo");
    /// assert_eq!(message.sent_at, ServerInstant(50_000));
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`SendChatError::Room`] with [`RoomError::NotAMember`] when `by` isn't
    /// in the room (nothing is published), and [`SendChatError::Repository`]
    /// when the room doesn't exist:
    ///
    /// ```
    /// use app::server::create_room::{CreateRoom, CreateRoomRequest};
    /// use app::server::send_chat::{SendChat, SendChatError};
    /// use app::testing::{InMemoryRooms, ManualClock, RecordingEvents, SequentialIds};
    /// use domain::chat::ChatText;
    /// use domain::ids::MemberId;
    /// use domain::member::DisplayName;
    /// use domain::room::RoomError;
    /// use domain::time::ServerInstant;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let rooms = InMemoryRooms::new();
    /// let events = RecordingEvents::new();
    /// let clock = ManualClock::new(ServerInstant(0));
    /// let created = CreateRoom::new(&rooms, SequentialIds::new(), &events)
    ///     .execute(CreateRoomRequest { host_name: DisplayName::parse("Ana")?, media: vec![] }, domain::ids::LinkId(1), ())
    ///     .await?;
    /// let before = events.deliveries().len();
    /// let result = SendChat::new(&rooms, &clock, &events)
    ///     .execute(created.room.code(), MemberId(9), ChatText::parse("hi")?)
    ///     .await;
    /// assert_eq!(result, Err(SendChatError::Room(RoomError::NotAMember(MemberId(9)))));
    /// assert_eq!(events.deliveries().len(), before);
    /// # Ok(()) }
    /// ```
    pub async fn execute(
        &self,
        code: &RoomCode,
        by: MemberId,
        text: ChatText,
    ) -> Result<Revision, SendChatError> {
        let outcome = self
            .rooms
            .update(code, |room| {
                let result = room.post_chat(by, text, self.clock.now()).map(|message| {
                    self.events
                        .publish(code, &RoomEvent::ChatPosted { message });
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
    use crate::testing::{InMemoryRooms, ManualClock, RecordingEvents};
    use domain::time::ServerInstant;

    #[tokio::test]
    async fn unknown_room() {
        let rooms = InMemoryRooms::new();
        let events = RecordingEvents::new();
        let clock = ManualClock::new(ServerInstant(0));
        let code = RoomCode::parse("K7Q2XM").unwrap();
        assert_eq!(
            SendChat::new(&rooms, &clock, &events)
                .execute(&code, MemberId(1), ChatText::parse("hi").unwrap())
                .await,
            Err(SendChatError::Repository(RepositoryError::NotFound(code)))
        );
    }
}
