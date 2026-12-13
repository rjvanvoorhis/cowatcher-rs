//! Echo suppression: telling the player's reaction to our own commands apart
//! from a genuine user action.
//!
//! Commands sent to the player make it emit pause, resume, and seek events of
//! its own. If those went back to the server as intents, two clients would
//! ping-pong forever. [`EchoFilter`] remembers what was commanded and
//! classifies each event.

use crate::playback::PlaybackIntent;
use crate::time::{LocalInstant, Millis};

/// How long a command's echo is waited for, in local time. Generous enough
/// for a slow seek on a big file, short enough that a real user action right
/// after is not swallowed for long.
pub const ECHO_WINDOW: Millis = Millis(3_000);

/// How far a seek echo may land from the commanded position. Players land on
/// the nearest frame or keyframe, not the exact millisecond.
pub const SEEK_ECHO_TOLERANCE: Millis = Millis(250);

/// What we tell the player to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerCommand {
    /// Jump to a position.
    Seek(Millis),
    /// Stop playing.
    Pause,
    /// Start playing.
    Resume,
}

/// Something the player reports happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerEvent {
    /// The player paused.
    Paused,
    /// The player resumed.
    Resumed,
    /// The player finished a seek to `to`.
    Seeked {
        /// Where it landed.
        to: Millis,
    },
}

impl PlayerEvent {
    /// The intent a genuine user action asks the room for.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::echo::PlayerEvent;
    /// use domain::playback::PlaybackIntent;
    /// use domain::time::Millis;
    ///
    /// assert_eq!(PlayerEvent::Paused.intent(), PlaybackIntent::Pause);
    /// assert_eq!(PlayerEvent::Resumed.intent(), PlaybackIntent::Play);
    /// assert_eq!(
    ///     PlayerEvent::Seeked { to: Millis(5) }.intent(),
    ///     PlaybackIntent::Seek(Millis(5)),
    /// );
    /// ```
    #[must_use]
    pub fn intent(self) -> PlaybackIntent {
        match self {
            PlayerEvent::Paused => PlaybackIntent::Pause,
            PlayerEvent::Resumed => PlaybackIntent::Play,
            PlayerEvent::Seeked { to } => PlaybackIntent::Seek(to),
        }
    }
}

/// Where a player event came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The echo of a command we sent; don't send it to the server.
    Echo,
    /// A genuine user action; send it as an intent.
    User,
}

/// Remembers commands sent to the player and recognizes their echoes.
///
/// # Examples
///
/// ```
/// use domain::echo::{EchoFilter, Origin, PlayerCommand, PlayerEvent};
/// use domain::time::{LocalInstant, Millis};
///
/// let mut filter = EchoFilter::new();
/// filter.expect(PlayerCommand::Seek(Millis(60_000)), LocalInstant(1_000));
/// let event = PlayerEvent::Seeked { to: Millis(60_040) };
/// assert_eq!(filter.classify(event, LocalInstant(1_300)), Origin::Echo);
/// assert_eq!(filter.pending(), 0);
/// // The expectation was used up, so the same event again is the user's.
/// assert_eq!(filter.classify(event, LocalInstant(1_400)), Origin::User);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EchoFilter {
    expected: Vec<(PlayerCommand, LocalInstant)>,
}

impl EchoFilter {
    /// An empty filter.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records that `command` was sent at `at`.
    pub fn expect(&mut self, command: PlayerCommand, at: LocalInstant) {
        self.drop_expired(at);
        self.expected.push((command, at));
    }

    /// Whether `event`, seen at `at`, is the echo of an expected command.
    /// A matching expectation is used up.
    pub fn classify(&mut self, event: PlayerEvent, at: LocalInstant) -> Origin {
        self.drop_expired(at);
        let found = self
            .expected
            .iter()
            .position(|(command, _)| Self::matches(*command, event));
        match found {
            Some(index) => {
                self.expected.remove(index);
                Origin::Echo
            }
            None => Origin::User,
        }
    }

    /// How many expectations are still pending (for tests and diagnostics).
    #[must_use]
    pub fn pending(&self) -> usize {
        self.expected.len()
    }

    /// Drops expectations older than [`ECHO_WINDOW`] at `now`, so a command
    /// whose echo never came stops counting as pending.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::echo::{EchoFilter, PlayerCommand};
    /// use domain::time::LocalInstant;
    ///
    /// let mut filter = EchoFilter::new();
    /// filter.expect(PlayerCommand::Pause, LocalInstant(0));
    /// filter.expire(LocalInstant(3_000)); // exactly at the window: kept
    /// assert_eq!(filter.pending(), 1);
    /// filter.expire(LocalInstant(3_001));
    /// assert_eq!(filter.pending(), 0);
    /// ```
    pub fn expire(&mut self, now: LocalInstant) {
        self.drop_expired(now);
    }

    fn drop_expired(&mut self, at: LocalInstant) {
        self.expected
            .retain(|(_, sent)| at.saturating_since(*sent) <= ECHO_WINDOW);
    }

    fn matches(command: PlayerCommand, event: PlayerEvent) -> bool {
        match (command, event) {
            (PlayerCommand::Pause, PlayerEvent::Paused)
            | (PlayerCommand::Resume, PlayerEvent::Resumed) => true,
            (PlayerCommand::Seek(target), PlayerEvent::Seeked { to }) => {
                to.abs_diff(target) <= SEEK_ECHO_TOLERANCE
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PlayerCommand::{Pause, Resume, Seek};

    struct Row {
        name: &'static str,
        expected: Vec<(PlayerCommand, u64)>,
        event: PlayerEvent,
        at: u64,
        origin: Origin,
        pending: usize,
    }

    fn row(
        name: &'static str,
        expected: Vec<(PlayerCommand, u64)>,
        event: PlayerEvent,
        at: u64,
        origin: Origin,
        pending: usize,
    ) -> Row {
        Row {
            name,
            expected,
            event,
            at,
            origin,
            pending,
        }
    }

    fn seeked(to: u64) -> PlayerEvent {
        PlayerEvent::Seeked { to: Millis(to) }
    }

    #[test]
    fn classification_table() {
        let rows = vec![
            row(
                "pause echo",
                vec![(Pause, 0)],
                PlayerEvent::Paused,
                100,
                Origin::Echo,
                0,
            ),
            row(
                "resume echo",
                vec![(Resume, 0)],
                PlayerEvent::Resumed,
                100,
                Origin::Echo,
                0,
            ),
            row(
                "kind mismatch",
                vec![(Pause, 0)],
                PlayerEvent::Resumed,
                100,
                Origin::User,
                1,
            ),
            row(
                "user with nothing expected",
                vec![],
                PlayerEvent::Paused,
                100,
                Origin::User,
                0,
            ),
            row(
                "at window",
                vec![(Pause, 0)],
                PlayerEvent::Paused,
                3_000,
                Origin::Echo,
                0,
            ),
            row(
                "one past window",
                vec![(Pause, 0)],
                PlayerEvent::Paused,
                3_001,
                Origin::User,
                0,
            ),
            row(
                "seek within tolerance",
                vec![(Seek(Millis(60_000)), 0)],
                seeked(60_250),
                100,
                Origin::Echo,
                0,
            ),
            row(
                "seek one over",
                vec![(Seek(Millis(60_000)), 0)],
                seeked(60_251),
                100,
                Origin::User,
                1,
            ),
            row(
                "seek below, at tolerance",
                vec![(Seek(Millis(60_000)), 0)],
                seeked(59_750),
                100,
                Origin::Echo,
                0,
            ),
            row(
                "two seeks, consumes first match",
                vec![(Seek(Millis(10_000)), 0), (Seek(Millis(20_000)), 0)],
                seeked(20_000),
                100,
                Origin::Echo,
                1,
            ),
        ];
        for r in rows {
            let mut filter = EchoFilter::new();
            for (command, at) in &r.expected {
                filter.expect(*command, LocalInstant(*at));
            }
            assert_eq!(
                filter.classify(r.event, LocalInstant(r.at)),
                r.origin,
                "{}",
                r.name
            );
            assert_eq!(filter.pending(), r.pending, "{}", r.name);
        }
    }

    #[test]
    fn two_seeks_leaves_the_first_pending() {
        let mut filter = EchoFilter::new();
        filter.expect(Seek(Millis(10_000)), LocalInstant(0));
        filter.expect(Seek(Millis(20_000)), LocalInstant(0));
        assert_eq!(
            filter.classify(seeked(20_000), LocalInstant(100)),
            Origin::Echo
        );
        assert_eq!(
            filter.classify(seeked(10_000), LocalInstant(100)),
            Origin::Echo
        );
        assert_eq!(filter.pending(), 0);
    }

    #[test]
    fn expect_drops_expired() {
        let mut filter = EchoFilter::new();
        filter.expect(Pause, LocalInstant(0));
        filter.expect(Resume, LocalInstant(3_001));
        assert_eq!(filter.pending(), 1);
    }
}
