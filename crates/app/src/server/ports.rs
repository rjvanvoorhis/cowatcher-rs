//! Port traits the server-side use cases depend on.

use domain::chat::ChatMessage;
use domain::ids::{MemberId, ReconnectToken, RoomCode};
use domain::media::MediaItem;
use domain::member::Member;
use domain::room::{ActiveMedia, Revision, Room};
use domain::time::ServerInstant;
use std::future::Future;
use std::sync::Arc;

/// Mints room codes, member ids, and reconnect tokens. Randomness lives behind this port.
pub trait IdGenerator {
    /// A fresh room code; may collide with an existing room's.
    fn room_code(&self) -> RoomCode;
    /// A fresh member id.
    fn member_id(&self) -> MemberId;
    /// A fresh random token; unguessable in production.
    fn reconnect_token(&self) -> ReconnectToken;
}

impl<P: IdGenerator + Sync> IdGenerator for &P {
    fn room_code(&self) -> RoomCode {
        (**self).room_code()
    }
    fn member_id(&self) -> MemberId {
        (**self).member_id()
    }
    fn reconnect_token(&self) -> ReconnectToken {
        (**self).reconnect_token()
    }
}

impl<P: IdGenerator + Send + Sync> IdGenerator for Arc<P> {
    fn room_code(&self) -> RoomCode {
        (**self).room_code()
    }
    fn member_id(&self) -> MemberId {
        (**self).member_id()
    }
    fn reconnect_token(&self) -> ReconnectToken {
        (**self).reconnect_token()
    }
}

/// The server's clock, in integer milliseconds. Read it inside
/// `RoomRepository::update` closures, so timestamps follow apply order.
pub trait ServerClock {
    /// The current server time.
    fn now(&self) -> ServerInstant;
}

impl<P: ServerClock + Sync> ServerClock for &P {
    fn now(&self) -> ServerInstant {
        (**self).now()
    }
}

impl<P: ServerClock + Send + Sync> ServerClock for Arc<P> {
    fn now(&self) -> ServerInstant {
        (**self).now()
    }
}

/// What to do with a room after an [`RoomRepository::update`] closure ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterUpdate {
    Keep,
    Delete,
}

/// Why a repository operation failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RepositoryError {
    #[error("room code {0} is already taken")]
    CodeTaken(RoomCode),
    #[error("no room with code {0}")]
    NotFound(RoomCode),
}

/// Storage for rooms.
pub trait RoomRepository {
    /// Stores a new room under its code. `CodeTaken` if one exists.
    fn insert(&self, room: Room) -> impl Future<Output = Result<(), RepositoryError>> + Send;

    /// Runs `f` on the stored room atomically (no other update interleaves),
    /// then keeps or deletes the room as `f` says. `NotFound` if absent.
    fn update<T, F>(
        &self,
        code: &RoomCode,
        f: F,
    ) -> impl Future<Output = Result<T, RepositoryError>> + Send
    where
        T: Send,
        F: FnOnce(&mut Room) -> (T, AfterUpdate) + Send;
}

impl<P: RoomRepository + Sync> RoomRepository for &P {
    fn insert(&self, room: Room) -> impl Future<Output = Result<(), RepositoryError>> + Send {
        (**self).insert(room)
    }

    fn update<T, F>(
        &self,
        code: &RoomCode,
        f: F,
    ) -> impl Future<Output = Result<T, RepositoryError>> + Send
    where
        T: Send,
        F: FnOnce(&mut Room) -> (T, AfterUpdate) + Send,
    {
        (**self).update(code, f)
    }
}

impl<P: RoomRepository + Send + Sync> RoomRepository for Arc<P> {
    fn insert(&self, room: Room) -> impl Future<Output = Result<(), RepositoryError>> + Send {
        (**self).insert(room)
    }

    fn update<T, F>(
        &self,
        code: &RoomCode,
        f: F,
    ) -> impl Future<Output = Result<T, RepositoryError>> + Send
    where
        T: Send,
        F: FnOnce(&mut Room) -> (T, AfterUpdate) + Send,
    {
        (**self).update(code, f)
    }
}

/// A change to a room that its members are told about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomEvent {
    /// `member` was admitted; the room is now at `revision`.
    MemberJoined { member: Member, revision: Revision },
    /// `member` left; `host` is the host afterwards (changed if the host left).
    MemberLeft {
        member: MemberId,
        host: MemberId,
        revision: Revision,
    },
    /// A member's connection dropped; they keep their seat for `RECONNECT_GRACE`.
    MemberDisconnected {
        member: MemberId,
        revision: Revision,
    },
    /// A disconnected member is back.
    MemberReconnected {
        member: MemberId,
        revision: Revision,
    },
    /// The host added `item`; the room is now at `revision`.
    MediaAdded { item: MediaItem, revision: Revision },
    /// The active item or its playback changed; `active` is the new value.
    PlaybackChanged {
        active: Option<ActiveMedia>,
        revision: Revision,
    },
    /// A member posted a chat message (no revision: chat doesn't bump it).
    ChatPosted { message: ChatMessage },
}

/// Delivers room events to the room's members.
///
/// Sync and non-blocking on purpose: use cases call it inside
/// `RoomRepository::update`'s closure, so a room's events go out in revision
/// order and a subscription starts exactly at the snapshot taken in the same
/// closure.
pub trait RoomEvents {
    /// How the adapter reaches one member; opaque to `app`.
    type Subscriber: Send;
    /// Delivers `code`'s future events to `member` through `subscriber`.
    fn subscribe(&self, code: &RoomCode, member: MemberId, subscriber: Self::Subscriber);
    /// Stops delivering to `member`; no-op if not subscribed.
    fn unsubscribe(&self, code: &RoomCode, member: MemberId);
    /// Delivers `event` to every current subscriber of `code`.
    fn publish(&self, code: &RoomCode, event: &RoomEvent);
}

impl<P: RoomEvents + Sync> RoomEvents for &P {
    type Subscriber = P::Subscriber;
    fn subscribe(&self, code: &RoomCode, member: MemberId, subscriber: Self::Subscriber) {
        (**self).subscribe(code, member, subscriber);
    }
    fn unsubscribe(&self, code: &RoomCode, member: MemberId) {
        (**self).unsubscribe(code, member);
    }
    fn publish(&self, code: &RoomCode, event: &RoomEvent) {
        (**self).publish(code, event);
    }
}

impl<P: RoomEvents + Send + Sync> RoomEvents for Arc<P> {
    type Subscriber = P::Subscriber;
    fn subscribe(&self, code: &RoomCode, member: MemberId, subscriber: Self::Subscriber) {
        (**self).subscribe(code, member, subscriber);
    }
    fn unsubscribe(&self, code: &RoomCode, member: MemberId) {
        (**self).unsubscribe(code, member);
    }
    fn publish(&self, code: &RoomCode, event: &RoomEvent) {
        (**self).publish(code, event);
    }
}
