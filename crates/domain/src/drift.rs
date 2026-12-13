//! Drift correction: what to tell the local player so it matches the room.

use crate::clock::ClockOffset;
use crate::echo::PlayerCommand;
use crate::playback::{Phase, PlaybackState};
use crate::time::{LocalInstant, Millis};

/// Seek tolerance while playing, on top of the clock offset's uncertainty.
/// Below this, a seek is more disruptive than the drift it fixes.
pub const PLAYING_TOLERANCE: Millis = Millis(300);

/// Seek tolerance while paused (positions don't depend on clocks then). About
/// two frames, because an exact seek lands on a frame boundary.
pub const PAUSED_TOLERANCE: Millis = Millis(100);

/// What the local player reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerStatus {
    /// Where the player is in the media.
    pub position: Millis,
    /// Whether the player is paused.
    pub paused: bool,
    /// Whether a seek is in progress (the position is meaningless then).
    pub seeking: bool,
}

/// What to tell the player: seek first (if any), then set pause (if any).
///
/// # Examples
///
/// ```
/// use domain::drift::Correction;
/// use domain::echo::PlayerCommand;
/// use domain::time::Millis;
///
/// assert!(Correction::NONE.is_none());
/// let both = Correction { seek: Some(Millis(10_000)), pause: Some(false) };
/// assert!(!both.is_none());
/// let commands: Vec<_> = both.commands().collect();
/// assert_eq!(commands, [PlayerCommand::Seek(Millis(10_000)), PlayerCommand::Resume]);
/// assert_eq!(Correction::NONE.commands().count(), 0);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Correction {
    /// Seek to this position, if any.
    pub seek: Option<Millis>,
    /// Set the player's pause state to this, if any.
    pub pause: Option<bool>,
}

impl Correction {
    /// Nothing to do.
    pub const NONE: Correction = Correction {
        seek: None,
        pause: None,
    };

    /// Whether there is nothing to do.
    #[must_use]
    pub fn is_none(&self) -> bool {
        self.seek.is_none() && self.pause.is_none()
    }

    /// The commands in the order to send them: the seek, then pause/resume.
    pub fn commands(&self) -> impl Iterator<Item = PlayerCommand> {
        self.seek
            .map(PlayerCommand::Seek)
            .into_iter()
            .chain(self.pause.map(|p| {
                if p {
                    PlayerCommand::Pause
                } else {
                    PlayerCommand::Resume
                }
            }))
    }
}

/// What to do so the player matches the room's state.
///
/// A drift exactly at the tolerance is not corrected; one millisecond more is.
/// While playing, the tolerance is [`PLAYING_TOLERANCE`] plus the clock
/// offset's uncertainty; while paused, [`PAUSED_TOLERANCE`]. Nothing is
/// corrected while the player is seeking.
///
/// # Examples
///
/// ```
/// use domain::clock::{ClockOffset, TimeSample};
/// use domain::drift::{Correction, PlayerStatus, correction};
/// use domain::playback::PlaybackState;
/// use domain::time::{LocalInstant, Millis, ServerInstant};
///
/// let target = PlaybackState::playing(Millis(0), ServerInstant(50_000), Millis(5_400_000))?;
/// let sample = TimeSample::new(LocalInstant(1_000), ServerInstant(50_120), LocalInstant(1_200))?;
/// let offset = ClockOffset::from_sample(&sample);
/// // Server time is 60_000, so the expected position is 10_000.
/// let now = LocalInstant(10_980);
///
/// let in_step = PlayerStatus { position: Millis(10_000), paused: false, seeking: false };
/// assert_eq!(correction(&target, &offset, now, in_step), Correction::NONE);
///
/// let behind = PlayerStatus { position: Millis(9_000), paused: false, seeking: false };
/// let fix = correction(&target, &offset, now, behind);
/// assert_eq!(fix, Correction { seek: Some(Millis(10_000)), pause: None });
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn correction(
    target: &PlaybackState,
    offset: &ClockOffset,
    now: LocalInstant,
    player: PlayerStatus,
) -> Correction {
    if player.seeking {
        return Correction::NONE;
    }
    let expected = target.position_at(offset.to_server(now));
    let room_paused = matches!(target.phase(), Phase::Paused { .. });
    let tolerance = if room_paused {
        PAUSED_TOLERANCE
    } else {
        PLAYING_TOLERANCE.saturating_add(offset.uncertainty())
    };
    Correction {
        seek: (player.position.abs_diff(expected) > tolerance).then_some(expected),
        pause: (player.paused != room_paused).then_some(room_paused),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::TimeSample;
    use crate::time::ServerInstant;

    const DURATION: Millis = Millis(5_400_000);

    fn offset() -> ClockOffset {
        let s = TimeSample::new(
            LocalInstant(1_000),
            ServerInstant(50_120),
            LocalInstant(1_200),
        )
        .unwrap();
        ClockOffset::from_sample(&s)
    }

    // Server time 60_000, so expected position 10_000 for `playing()`.
    const NOW: LocalInstant = LocalInstant(10_980);

    fn playing() -> PlaybackState {
        PlaybackState::playing(Millis(0), ServerInstant(50_000), DURATION).unwrap()
    }

    fn paused() -> PlaybackState {
        PlaybackState::paused(Millis(10_000), DURATION).unwrap()
    }

    fn status(position: u64, paused: bool) -> PlayerStatus {
        PlayerStatus {
            position: Millis(position),
            paused,
            seeking: false,
        }
    }

    fn fix(seek: Option<u64>, pause: Option<bool>) -> Correction {
        Correction {
            seek: seek.map(Millis),
            pause,
        }
    }

    fn check(name: &str, target: &PlaybackState, player: PlayerStatus, expect: Correction) {
        assert_eq!(correction(target, &offset(), NOW, player), expect, "{name}");
    }

    #[test]
    fn correction_table() {
        let seeking = PlayerStatus {
            position: Millis(0),
            paused: true,
            seeking: true,
        };
        let seek_back = fix(Some(10_000), None);
        let (play, rest) = (playing(), paused());

        check(
            "in sync, playing",
            &play,
            status(10_000, false),
            Correction::NONE,
        );
        check(
            "playing, drift at tolerance (400)",
            &play,
            status(10_400, false),
            Correction::NONE,
        );
        check(
            "playing, drift one over (401)",
            &play,
            status(10_401, false),
            seek_back,
        );
        check(
            "playing, drift behind, one over",
            &play,
            status(9_599, false),
            seek_back,
        );
        check(
            "paused, at tolerance (100)",
            &rest,
            status(10_100, true),
            Correction::NONE,
        );
        check("paused, one over", &rest, status(10_101, true), seek_back);
        check(
            "room paused, player playing, in place",
            &rest,
            status(10_050, false),
            fix(None, Some(true)),
        );
        check(
            "room playing, player paused and behind",
            &play,
            status(2_000, true),
            fix(Some(10_000), Some(false)),
        );
        check(
            "seeking suppresses everything",
            &play,
            seeking,
            Correction::NONE,
        );
    }

    #[test]
    fn zero_uncertainty_uses_300() {
        let sample = TimeSample::new(
            LocalInstant(1_000),
            ServerInstant(50_000),
            LocalInstant(1_000),
        )
        .unwrap();
        let zero_rtt = ClockOffset::from_sample(&sample);
        // Offset 49_000: local 11_000 is server 60_000, expected position 10_000.
        let now = LocalInstant(11_000);
        let at = correction(&playing(), &zero_rtt, now, status(10_300, false));
        assert_eq!(at, Correction::NONE);
        let over = correction(&playing(), &zero_rtt, now, status(10_301, false));
        assert_eq!(over, fix(Some(10_000), None));
    }

    #[test]
    fn clamped_at_end() {
        // Unclamped, the expected position would be 11_000.
        let target =
            PlaybackState::playing(Millis(0), ServerInstant(49_000), Millis(10_000)).unwrap();
        check(
            "clamped at end",
            &target,
            status(10_000, false),
            Correction::NONE,
        );
    }

    #[test]
    fn commands_order() {
        let both = fix(Some(5), Some(true));
        assert_eq!(
            both.commands().collect::<Vec<_>>(),
            [PlayerCommand::Seek(Millis(5)), PlayerCommand::Pause]
        );
        assert_eq!(
            fix(None, Some(false)).commands().collect::<Vec<_>>(),
            [PlayerCommand::Resume]
        );
        assert_eq!(Correction::NONE.commands().count(), 0);
    }
}
