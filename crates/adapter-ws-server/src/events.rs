//! Fans room events out to member connections.

use crate::mapping::event_message;
use app::server::ports::{RoomEvent, RoomEvents};
use domain::ids::{MemberId, RoomCode};
use protocol::ServerMessage;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use tokio::sync::mpsc::{self, error::TrySendError};

/// How many undelivered events a member may have queued before it is dropped.
pub const EVENT_BUFFER: usize = 64;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

type Members = HashMap<MemberId, mpsc::Sender<ServerMessage>>;

/// Fans room events out to member connections. Implements [`RoomEvents`].
///
/// A member whose queue is full is dropped from the room's subscribers: its
/// connection sees the channel close and leaves the room.
#[derive(Debug, Default)]
pub struct Broadcaster {
    rooms: Mutex<HashMap<RoomCode, Members>>,
}

impl Broadcaster {
    /// A broadcaster with no subscribers.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl RoomEvents for Broadcaster {
    type Subscriber = mpsc::Sender<ServerMessage>;

    fn subscribe(&self, code: &RoomCode, member: MemberId, subscriber: Self::Subscriber) {
        lock(&self.rooms)
            .entry(code.clone())
            .or_default()
            .insert(member, subscriber);
    }

    fn unsubscribe(&self, code: &RoomCode, member: MemberId) {
        let mut rooms = lock(&self.rooms);
        if let Some(members) = rooms.get_mut(code) {
            members.remove(&member);
            if members.is_empty() {
                rooms.remove(code);
            }
        }
    }

    fn publish(&self, code: &RoomCode, event: &RoomEvent) {
        let Some(message) = event_message(event) else {
            return;
        };
        let mut rooms = lock(&self.rooms);
        let Some(members) = rooms.get_mut(code) else {
            return;
        };
        members.retain(|member, tx| match tx.try_send(message.clone()) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                tracing::warn!("member {member:?} in room {code} fell behind, dropping");
                false
            }
            Err(TrySendError::Closed(_)) => false,
        });
        if members.is_empty() {
            rooms.remove(code);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use domain::member::{DisplayName, Member};
    use domain::room::Revision;
    use tokio::sync::mpsc::error::TryRecvError;

    fn code() -> RoomCode {
        RoomCode::parse("K7Q2XM").unwrap()
    }

    fn event() -> RoomEvent {
        RoomEvent::MemberJoined {
            member: Member {
                id: MemberId(3),
                name: DisplayName::parse("Cy").unwrap(),
            },
            revision: Revision(2),
        }
    }

    #[test]
    fn publish_reaches_subscribers_except_unsubscribed() {
        let broadcaster = Broadcaster::new();
        let (tx1, mut rx1) = mpsc::channel(EVENT_BUFFER);
        let (tx2, mut rx2) = mpsc::channel(EVENT_BUFFER);
        let (tx3, mut rx3) = mpsc::channel(EVENT_BUFFER);
        broadcaster.subscribe(&code(), MemberId(1), tx1);
        broadcaster.subscribe(&code(), MemberId(2), tx2);
        broadcaster.subscribe(&code(), MemberId(3), tx3);
        broadcaster.unsubscribe(&code(), MemberId(2));
        broadcaster.publish(&code(), &event());
        let expected = event_message(&event()).unwrap();
        assert_eq!(rx1.try_recv(), Ok(expected.clone()));
        assert_eq!(rx3.try_recv(), Ok(expected));
        assert_eq!(rx2.try_recv(), Err(TryRecvError::Disconnected));
    }

    #[test]
    fn a_full_queue_gets_the_member_dropped() {
        let broadcaster = Broadcaster::new();
        let (tx, mut rx) = mpsc::channel(EVENT_BUFFER);
        broadcaster.subscribe(&code(), MemberId(1), tx);
        for _ in 0..EVENT_BUFFER {
            broadcaster.publish(&code(), &event());
        }
        // The queue is now full; this publish drops the member.
        broadcaster.publish(&code(), &event());
        for _ in 0..EVENT_BUFFER {
            assert_eq!(rx.try_recv(), Ok(event_message(&event()).unwrap()));
        }
        assert_eq!(rx.try_recv(), Err(TryRecvError::Disconnected));
    }
}
