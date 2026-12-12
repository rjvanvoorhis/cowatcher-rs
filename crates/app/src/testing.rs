//! In-memory implementations of the server ports.
//!
//! Used by tests, and by `bin-server` for its ephemeral, in-process room
//! store: rooms are not meant to outlive the process.

use crate::server::ports::{AfterUpdate, IdGenerator, RepositoryError, RoomRepository};
use domain::ids::{MemberId, RoomCode};
use domain::room::Room;
use std::collections::{HashMap, VecDeque};
use std::future::{Future, ready};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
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

/// Predictable ids: member ids count up from 1; room codes come from a queue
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
/// ```
#[derive(Debug, Default)]
pub struct SequentialIds {
    members: AtomicU64,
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
