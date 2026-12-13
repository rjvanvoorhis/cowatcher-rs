//! In-memory implementations of the server and client ports.
//!
//! Used by tests, and by `bin-server` for its ephemeral, in-process room
//! store: rooms are not meant to outlive the process.

mod client;

pub use client::{FakeGateway, FakePlayer, FixedFingerprinter, GatewayCall, ManualLocalClock};

use crate::server::ports::{
    AfterUpdate, IdGenerator, RepositoryError, RoomEvent, RoomEvents, RoomRepository, ServerClock,
};
use domain::ids::{MemberId, ReconnectToken, RoomCode};
use domain::room::Room;
use domain::time::{Millis, ServerInstant};
use std::collections::{HashMap, VecDeque};
use std::future::{Future, ready};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Rooms held in a map behind a mutex.
///
/// # Examples
///
/// ```
/// use app::testing::InMemoryRooms;
///
/// let rooms = InMemoryRooms::new();
/// assert!(rooms.is_empty());
/// assert_eq!(rooms.len(), 0);
/// ```
#[derive(Debug, Default)]
pub struct InMemoryRooms {
    rooms: Mutex<HashMap<RoomCode, Room>>,
}

impl InMemoryRooms {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many rooms are stored.
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(app::testing::InMemoryRooms::new().len(), 0);
    /// ```
    #[must_use]
    pub fn len(&self) -> usize {
        lock(&self.rooms).len()
    }

    /// Whether no rooms are stored.
    ///
    /// # Examples
    ///
    /// ```
    /// assert!(app::testing::InMemoryRooms::new().is_empty());
    /// ```
    #[must_use]
    pub fn is_empty(&self) -> bool {
        lock(&self.rooms).is_empty()
    }

    /// A copy of the stored room with this code.
    ///
    /// # Examples
    ///
    /// ```
    /// use app::testing::InMemoryRooms;
    /// use domain::ids::RoomCode;
    ///
    /// let code = RoomCode::parse("K7Q2XM")?;
    /// assert!(InMemoryRooms::new().get(&code).is_none());
    /// # Ok::<(), domain::ids::RoomCodeError>(())
    /// ```
    #[must_use]
    pub fn get(&self, code: &RoomCode) -> Option<Room> {
        lock(&self.rooms).get(code).cloned()
    }
}

impl RoomRepository for InMemoryRooms {
    fn insert(&self, room: Room) -> impl Future<Output = Result<(), RepositoryError>> + Send {
        let mut rooms = lock(&self.rooms);
        let result = if rooms.contains_key(room.code()) {
            Err(RepositoryError::CodeTaken(room.code().clone()))
        } else {
            rooms.insert(room.code().clone(), room);
            Ok(())
        };
        ready(result)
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
        let mut rooms = lock(&self.rooms);
        let result = match rooms.get_mut(code) {
            None => Err(RepositoryError::NotFound(code.clone())),
            Some(room) => {
                let (value, after) = f(room);
                if after == AfterUpdate::Delete {
                    rooms.remove(code);
                }
                Ok(value)
            }
        };
        ready(result)
    }
}

/// Predictable ids: member ids count up from 1; reconnect tokens are
/// `token-1`, `token-2`, ...; room codes come from a queue
/// given to [`SequentialIds::with_codes`] first, then count up from `AAAAAA`.
///
/// # Examples
///
/// ```
/// use app::server::ports::IdGenerator;
/// use app::testing::SequentialIds;
/// use domain::ids::MemberId;
///
/// let ids = SequentialIds::new();
/// assert_eq!(ids.member_id(), MemberId(1));
/// assert_eq!(ids.member_id(), MemberId(2));
/// assert_eq!(ids.room_code().as_str(), "AAAAAA");
/// assert_eq!(ids.room_code().as_str(), "AAAAAB");
/// assert_eq!(ids.reconnect_token().as_str(), "token-1");
/// ```
#[derive(Debug, Default)]
pub struct SequentialIds {
    members: AtomicU64,
    tokens: AtomicU64,
    codes: Mutex<VecDeque<RoomCode>>,
    next_code: AtomicU64,
}

impl SequentialIds {
    /// Ids starting from 1 and `AAAAAA`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Hands out `codes` first (in order), then the counting codes.
    ///
    /// # Examples
    ///
    /// ```
    /// use app::server::ports::IdGenerator;
    /// use app::testing::SequentialIds;
    /// use domain::ids::RoomCode;
    ///
    /// let first = RoomCode::parse("K7Q2XM")?;
    /// let ids = SequentialIds::with_codes([first.clone()]);
    /// assert_eq!(ids.room_code(), first);
    /// assert_eq!(ids.room_code().as_str(), "AAAAAA");
    /// # Ok::<(), domain::ids::RoomCodeError>(())
    /// ```
    #[must_use]
    pub fn with_codes(codes: impl IntoIterator<Item = RoomCode>) -> Self {
        SequentialIds {
            codes: Mutex::new(codes.into_iter().collect()),
            ..Self::default()
        }
    }
}

impl IdGenerator for SequentialIds {
    fn room_code(&self) -> RoomCode {
        if let Some(code) = lock(&self.codes).pop_front() {
            return code;
        }
        let mut n = self.next_code.fetch_add(1, Ordering::Relaxed);
        let mut indices = [0usize; RoomCode::LEN];
        for slot in indices.iter_mut().rev() {
            *slot = usize::try_from(n % 32).unwrap_or_default(); // always fits
            n /= 32;
        }
        RoomCode::from_alphabet_indices(indices)
    }

    fn member_id(&self) -> MemberId {
        MemberId(self.members.fetch_add(1, Ordering::Relaxed) + 1)
    }

    #[expect(clippy::expect_used, reason = "token-<n> is always a valid token")]
    fn reconnect_token(&self) -> ReconnectToken {
        let n = self.tokens.fetch_add(1, Ordering::Relaxed) + 1;
        ReconnectToken::parse(&format!("token-{n}")).expect("token-<n> is always a valid token")
    }
}

/// A clock that only moves when told to.
///
/// # Examples
///
/// ```
/// use app::server::ports::ServerClock;
/// use app::testing::ManualClock;
/// use domain::time::{Millis, ServerInstant};
///
/// let clock = ManualClock::new(ServerInstant(50_000));
/// assert_eq!(clock.now(), ServerInstant(50_000));
/// clock.advance(Millis(250));
/// assert_eq!(clock.now(), ServerInstant(50_250));
/// clock.set(ServerInstant(7));
/// assert_eq!(clock.now(), ServerInstant(7));
/// clock.set(ServerInstant(u64::MAX));
/// clock.advance(Millis(1)); // saturates
/// assert_eq!(clock.now(), ServerInstant(u64::MAX));
/// ```
#[derive(Debug, Default)]
pub struct ManualClock {
    now: AtomicU64,
}

impl ManualClock {
    /// A clock reading `start`.
    #[must_use]
    pub fn new(start: ServerInstant) -> Self {
        ManualClock {
            now: AtomicU64::new(start.0),
        }
    }

    /// Moves the clock to `to`.
    pub fn set(&self, to: ServerInstant) {
        self.now.store(to.0, Ordering::SeqCst);
    }

    /// Moves the clock forward by `by`, saturating at the maximum.
    pub fn advance(&self, by: Millis) {
        // The closure always returns `Some`, so `try_update` cannot fail.
        let _ = self
            .now
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                Some(n.saturating_add(by.0))
            });
    }
}

impl ServerClock for ManualClock {
    fn now(&self) -> ServerInstant {
        ServerInstant(self.now.load(Ordering::SeqCst))
    }
}

/// One `publish` call: who was subscribed at that moment, and what was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub code: RoomCode,
    pub to: Vec<MemberId>,
    pub event: RoomEvent,
}

#[derive(Debug, Default)]
struct Recorded {
    subscribers: HashMap<RoomCode, Vec<MemberId>>,
    deliveries: Vec<Delivery>,
}

/// Records subscriptions and deliveries. `Subscriber = ()`.
///
/// # Examples
///
/// ```
/// use app::server::ports::{RoomEvent, RoomEvents};
/// use app::testing::{Delivery, RecordingEvents};
/// use domain::ids::{MemberId, ReconnectToken, RoomCode};
/// use domain::room::Revision;
///
/// let events = RecordingEvents::new();
/// let code = RoomCode::parse("K7Q2XM")?;
/// events.subscribe(&code, MemberId(1), ());
/// let event = RoomEvent::MemberLeft { member: MemberId(2), host: MemberId(1), revision: Revision(3) };
/// events.publish(&code, &event);
/// assert_eq!(events.subscribers(&code), vec![MemberId(1)]);
/// assert_eq!(
///     events.deliveries(),
///     vec![Delivery { code: code.clone(), to: vec![MemberId(1)], event }],
/// );
/// events.unsubscribe(&code, MemberId(1));
/// assert!(events.subscribers(&code).is_empty());
/// # Ok::<(), domain::ids::RoomCodeError>(())
/// ```
#[derive(Debug, Default)]
pub struct RecordingEvents {
    state: Mutex<Recorded>,
}

impl RecordingEvents {
    /// A recorder with no subscribers and no deliveries.
    ///
    /// # Examples
    ///
    /// ```
    /// assert!(app::testing::RecordingEvents::new().deliveries().is_empty());
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Members subscribed to `code`, in subscription order.
    ///
    /// # Examples
    ///
    /// ```
    /// use app::testing::RecordingEvents;
    /// use domain::ids::RoomCode;
    ///
    /// let code = RoomCode::parse("K7Q2XM")?;
    /// assert!(RecordingEvents::new().subscribers(&code).is_empty());
    /// # Ok::<(), domain::ids::RoomCodeError>(())
    /// ```
    #[must_use]
    pub fn subscribers(&self, code: &RoomCode) -> Vec<MemberId> {
        lock(&self.state)
            .subscribers
            .get(code)
            .cloned()
            .unwrap_or_default()
    }

    /// Every `publish` so far, in order.
    ///
    /// # Examples
    ///
    /// ```
    /// assert!(app::testing::RecordingEvents::new().deliveries().is_empty());
    /// ```
    #[must_use]
    pub fn deliveries(&self) -> Vec<Delivery> {
        lock(&self.state).deliveries.clone()
    }
}

impl RoomEvents for RecordingEvents {
    type Subscriber = ();

    fn subscribe(&self, code: &RoomCode, member: MemberId, (): ()) {
        let mut state = lock(&self.state);
        let members = state.subscribers.entry(code.clone()).or_default();
        if !members.contains(&member) {
            members.push(member);
        }
    }

    fn unsubscribe(&self, code: &RoomCode, member: MemberId) {
        let mut state = lock(&self.state);
        if let Some(members) = state.subscribers.get_mut(code) {
            members.retain(|m| *m != member);
            if members.is_empty() {
                state.subscribers.remove(code);
            }
        }
    }

    fn publish(&self, code: &RoomCode, event: &RoomEvent) {
        let mut state = lock(&self.state);
        let to = state.subscribers.get(code).cloned().unwrap_or_default();
        state.deliveries.push(Delivery {
            code: code.clone(),
            to,
            event: event.clone(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counting_codes() {
        let ids = SequentialIds::new();
        let got: Vec<_> = (0..33).map(|_| ids.room_code().to_string()).collect();
        assert_eq!(got[0], "AAAAAA");
        assert_eq!(got[1], "AAAAAB");
        assert_eq!(got[32], "AAAABA");
    }
}
