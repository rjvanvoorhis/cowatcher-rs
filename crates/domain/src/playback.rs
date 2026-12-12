//! A room's authoritative playback state, and the transitions intents cause.
//!
//! The current position is never stored while playing: a playing state keeps
//! its anchor (where it started and when, by the server clock) and the
//! position at any moment is computed from that.

use crate::time::{Millis, ServerInstant};
use thiserror::Error;

/// Whether the media is paused or playing, with the data each case needs.
///
/// Plain data: on its own it doesn't know the media's duration. A valid one
/// only comes from [`PlaybackState::phase`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Stopped at `at`.
    Paused { at: Millis },
    /// Playing at normal speed, having been at `from` at server time `since`.
    Playing { from: Millis, since: ServerInstant },
}

/// What a member asks the room's playback to do.
///
/// # Examples
///
/// ```
/// use domain::playback::PlaybackIntent;
/// use domain::time::Millis;
///
/// assert_eq!(PlaybackIntent::Seek(Millis(5)), PlaybackIntent::Seek(Millis(5)));
/// assert_ne!(PlaybackIntent::Play, PlaybackIntent::Pause);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackIntent {
    /// Start or keep playing.
    Play,
    /// Stop where playback has reached.
    Pause,
    /// Jump to a position, keeping paused/playing.
    Seek(Millis),
}

/// Why a playback state couldn't be built or changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PlaybackError {
    #[error("media duration must be greater than zero")]
    ZeroDuration,
    #[error("position {position} is past the end of the media ({duration})")]
    PastEnd { position: Millis, duration: Millis },
    #[error("playback is at the end of the media; seek before playing")]
    AtEnd,
}

/// Paused or playing media of a known, non-zero duration, with no position
/// past the end.
///
/// Fields are private so those invariants hold:
///
/// ```compile_fail
/// use domain::playback::{Phase, PlaybackState};
/// use domain::time::Millis;
///
/// let _ = PlaybackState { duration: Millis(0), phase: Phase::Paused { at: Millis(5) } };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaybackState {
    duration: Millis,
    phase: Phase,
}

impl PlaybackState {
    /// Media paused at `at`.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::playback::{Phase, PlaybackError, PlaybackState};
    /// use domain::time::Millis;
    ///
    /// let state = PlaybackState::paused(Millis(0), Millis(90_000))?;
    /// assert_eq!(state.phase(), Phase::Paused { at: Millis(0) });
    /// assert_eq!(state.duration(), Millis(90_000));
    ///
    /// // Paused exactly at the end is allowed.
    /// assert!(PlaybackState::paused(Millis(90_000), Millis(90_000)).is_ok());
    /// # Ok::<(), PlaybackError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`PlaybackError::ZeroDuration`] if `duration` is zero, and
    /// [`PlaybackError::PastEnd`] if `at` is past `duration`:
    ///
    /// ```
    /// use domain::playback::{PlaybackError, PlaybackState};
    /// use domain::time::Millis;
    ///
    /// assert_eq!(PlaybackState::paused(Millis(0), Millis(0)), Err(PlaybackError::ZeroDuration));
    /// assert_eq!(
    ///     PlaybackState::paused(Millis(90_001), Millis(90_000)),
    ///     Err(PlaybackError::PastEnd { position: Millis(90_001), duration: Millis(90_000) }),
    /// );
    /// ```
    pub fn paused(at: Millis, duration: Millis) -> Result<Self, PlaybackError> {
        Self::checked(Phase::Paused { at }, at, duration)
    }

    /// Media playing, having been at `from` at server time `since`.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::playback::{Phase, PlaybackError, PlaybackState};
    /// use domain::time::{Millis, ServerInstant};
    ///
    /// let state = PlaybackState::playing(Millis(30_000), ServerInstant(1_000), Millis(90_000))?;
    /// assert_eq!(state.phase(), Phase::Playing { from: Millis(30_000), since: ServerInstant(1_000) });
    /// # Ok::<(), PlaybackError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The same as [`PlaybackState::paused`]: [`PlaybackError::ZeroDuration`]
    /// or [`PlaybackError::PastEnd`] for `from`.
    ///
    /// ```
    /// use domain::playback::{PlaybackError, PlaybackState};
    /// use domain::time::{Millis, ServerInstant};
    ///
    /// assert_eq!(
    ///     PlaybackState::playing(Millis(0), ServerInstant(1_000), Millis(0)),
    ///     Err(PlaybackError::ZeroDuration),
    /// );
    /// assert_eq!(
    ///     PlaybackState::playing(Millis(95_000), ServerInstant(1_000), Millis(90_000)),
    ///     Err(PlaybackError::PastEnd { position: Millis(95_000), duration: Millis(90_000) }),
    /// );
    /// ```
    pub fn playing(
        from: Millis,
        since: ServerInstant,
        duration: Millis,
    ) -> Result<Self, PlaybackError> {
        Self::checked(Phase::Playing { from, since }, from, duration)
    }

    /// The media's length.
    #[must_use]
    pub fn duration(&self) -> Millis {
        self.duration
    }

    /// Whether paused or playing, and its anchor.
    #[must_use]
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The media position at server time `now`, never past the end.
    ///
    /// If `now` is before a playing state's `since` (a client's estimate of
    /// server time can lag slightly), the position is `from`.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::playback::{PlaybackError, PlaybackState};
    /// use domain::time::{Millis, ServerInstant};
    ///
    /// let paused = PlaybackState::paused(Millis(12_000), Millis(90_000))?;
    /// assert_eq!(paused.position_at(ServerInstant(999_999)), Millis(12_000));
    ///
    /// let playing = PlaybackState::playing(Millis(30_000), ServerInstant(1_000), Millis(90_000))?;
    /// assert_eq!(playing.position_at(ServerInstant(6_000)), Millis(35_000));
    /// assert_eq!(playing.position_at(ServerInstant(500)), Millis(30_000)); // before `since`
    /// assert_eq!(playing.position_at(ServerInstant(500_000)), Millis(90_000)); // clamped
    /// # Ok::<(), PlaybackError>(())
    /// ```
    ///
    /// Positions are media time and instants are server time; they don't mix:
    ///
    /// ```compile_fail
    /// use domain::playback::PlaybackState;
    /// use domain::time::Millis;
    ///
    /// let paused = PlaybackState::paused(Millis(0), Millis(90_000)).unwrap();
    /// let _ = paused.position_at(Millis(5_000));
    /// ```
    #[must_use]
    pub fn position_at(&self, now: ServerInstant) -> Millis {
        match self.phase {
            Phase::Paused { at } => at,
            Phase::Playing { from, since } => from
                .saturating_add(now.saturating_since(since))
                .min(self.duration),
        }
    }

    /// Whether the position at `now` is the end of the media.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::playback::{PlaybackError, PlaybackState};
    /// use domain::time::{Millis, ServerInstant};
    ///
    /// let playing = PlaybackState::playing(Millis(80_000), ServerInstant(0), Millis(90_000))?;
    /// assert!(!playing.is_at_end(ServerInstant(9_999)));
    /// assert!(playing.is_at_end(ServerInstant(10_000)));
    /// # Ok::<(), PlaybackError>(())
    /// ```
    #[must_use]
    pub fn is_at_end(&self, now: ServerInstant) -> bool {
        self.position_at(now) == self.duration
    }

    /// Starts playing from the current position at server time `now`.
    /// Already playing: nothing changes (the anchor is kept).
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::playback::{Phase, PlaybackError, PlaybackState};
    /// use domain::time::{Millis, ServerInstant};
    ///
    /// let mut state = PlaybackState::paused(Millis(12_000), Millis(90_000))?;
    /// state.play(ServerInstant(5_000))?;
    /// assert_eq!(state.phase(), Phase::Playing { from: Millis(12_000), since: ServerInstant(5_000) });
    ///
    /// // Playing again later keeps the original anchor.
    /// state.play(ServerInstant(8_000))?;
    /// assert_eq!(state.phase(), Phase::Playing { from: Millis(12_000), since: ServerInstant(5_000) });
    /// # Ok::<(), PlaybackError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`PlaybackError::AtEnd`] if the position at `now` is the end of the
    /// media; the state is unchanged.
    ///
    /// ```
    /// use domain::playback::{PlaybackError, PlaybackState};
    /// use domain::time::{Millis, ServerInstant};
    ///
    /// let mut state = PlaybackState::paused(Millis(90_000), Millis(90_000))?;
    /// let before = state;
    /// assert_eq!(state.play(ServerInstant(5_000)), Err(PlaybackError::AtEnd));
    /// assert_eq!(state, before);
    /// # Ok::<(), PlaybackError>(())
    /// ```
    pub fn play(&mut self, now: ServerInstant) -> Result<(), PlaybackError> {
        if self.is_at_end(now) {
            return Err(PlaybackError::AtEnd);
        }
        if let Phase::Paused { at } = self.phase {
            self.phase = Phase::Playing {
                from: at,
                since: now,
            };
        }
        Ok(())
    }

    /// Pauses at the position reached at server time `now`.
    /// Already paused: nothing changes.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::playback::{Phase, PlaybackError, PlaybackState};
    /// use domain::time::{Millis, ServerInstant};
    ///
    /// let mut state = PlaybackState::playing(Millis(30_000), ServerInstant(1_000), Millis(90_000))?;
    /// state.pause(ServerInstant(3_500));
    /// assert_eq!(state.phase(), Phase::Paused { at: Millis(32_500) });
    ///
    /// state.pause(ServerInstant(9_000));
    /// assert_eq!(state.phase(), Phase::Paused { at: Millis(32_500) });
    ///
    /// // Pausing after the media has run out stops at the end.
    /// let mut ran_out = PlaybackState::playing(Millis(80_000), ServerInstant(0), Millis(90_000))?;
    /// ran_out.pause(ServerInstant(60_000));
    /// assert_eq!(ran_out.phase(), Phase::Paused { at: Millis(90_000) });
    /// # Ok::<(), PlaybackError>(())
    /// ```
    pub fn pause(&mut self, now: ServerInstant) {
        self.phase = Phase::Paused {
            at: self.position_at(now),
        };
    }

    /// Moves to `to` at server time `now`, staying paused or playing.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::playback::{Phase, PlaybackError, PlaybackState};
    /// use domain::time::{Millis, ServerInstant};
    ///
    /// let mut paused = PlaybackState::paused(Millis(0), Millis(90_000))?;
    /// paused.seek(Millis(45_000), ServerInstant(2_000))?;
    /// assert_eq!(paused.phase(), Phase::Paused { at: Millis(45_000) });
    ///
    /// let mut playing = PlaybackState::playing(Millis(0), ServerInstant(0), Millis(90_000))?;
    /// playing.seek(Millis(45_000), ServerInstant(2_000))?;
    /// assert_eq!(playing.phase(), Phase::Playing { from: Millis(45_000), since: ServerInstant(2_000) });
    /// # Ok::<(), PlaybackError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`PlaybackError::PastEnd`] if `to` is past the end of the media; the
    /// state is unchanged.
    ///
    /// ```
    /// use domain::playback::{PlaybackError, PlaybackState};
    /// use domain::time::{Millis, ServerInstant};
    ///
    /// let mut state = PlaybackState::playing(Millis(0), ServerInstant(0), Millis(90_000))?;
    /// let before = state;
    /// assert_eq!(
    ///     state.seek(Millis(90_001), ServerInstant(2_000)),
    ///     Err(PlaybackError::PastEnd { position: Millis(90_001), duration: Millis(90_000) }),
    /// );
    /// assert_eq!(state, before);
    /// # Ok::<(), PlaybackError>(())
    /// ```
    pub fn seek(&mut self, to: Millis, now: ServerInstant) -> Result<(), PlaybackError> {
        check_position(to, self.duration)?;
        self.phase = match self.phase {
            Phase::Paused { .. } => Phase::Paused { at: to },
            Phase::Playing { .. } => Phase::Playing {
                from: to,
                since: now,
            },
        };
        Ok(())
    }

    fn checked(phase: Phase, position: Millis, duration: Millis) -> Result<Self, PlaybackError> {
        check_position(position, duration)?;
        Ok(Self { duration, phase })
    }
}

fn check_position(position: Millis, duration: Millis) -> Result<(), PlaybackError> {
    if duration == Millis(0) {
        Err(PlaybackError::ZeroDuration)
    } else if position > duration {
        Err(PlaybackError::PastEnd { position, duration })
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DURATION: Millis = Millis(90_000);

    /// `position_at` for a state playing from 30s at server time 10s, at and
    /// around each boundary: before the anchor, at it, mid-play, one ms before
    /// the end, exactly the end, and long after.
    #[test]
    fn position_at_boundaries() {
        let state = PlaybackState::playing(Millis(30_000), ServerInstant(10_000), DURATION)
            .expect("valid state");
        let cases = [
            ("well before since", 0, 30_000),
            ("one ms before since", 9_999, 30_000),
            ("at since", 10_000, 30_000),
            ("one ms after since", 10_001, 30_001),
            ("mid-play", 40_000, 60_000),
            ("one ms before end", 69_999, 89_999),
            ("exactly end", 70_000, 90_000),
            ("one ms after end", 70_001, 90_000),
            ("clock at u64::MAX", u64::MAX, 90_000),
        ];
        for (name, now, expected) in cases {
            assert_eq!(
                state.position_at(ServerInstant(now)),
                Millis(expected),
                "{name}"
            );
        }
    }

    #[test]
    fn position_boundaries_for_constructors_and_seek() {
        for (name, position, ok) in [
            ("start", 0, true),
            ("one ms before end", 89_999, true),
            ("exactly end", 90_000, true),
            ("one ms past end", 90_001, false),
        ] {
            assert_eq!(
                PlaybackState::paused(Millis(position), DURATION).is_ok(),
                ok,
                "paused: {name}"
            );
            assert_eq!(
                PlaybackState::playing(Millis(position), ServerInstant(0), DURATION).is_ok(),
                ok,
                "playing: {name}"
            );
            let mut state = PlaybackState::paused(Millis(0), DURATION).expect("valid state");
            assert_eq!(
                state.seek(Millis(position), ServerInstant(0)).is_ok(),
                ok,
                "seek: {name}"
            );
        }
    }

    #[test]
    fn play_fails_once_playback_has_run_out() {
        let mut state = PlaybackState::playing(Millis(80_000), ServerInstant(0), DURATION)
            .expect("valid state");
        assert_eq!(state.play(ServerInstant(9_999)), Ok(()));
        let before = state;
        assert_eq!(state.play(ServerInstant(10_000)), Err(PlaybackError::AtEnd));
        assert_eq!(state, before);
    }

    #[test]
    fn seek_then_play_from_end_works() {
        let mut state = PlaybackState::paused(DURATION, DURATION).expect("valid state");
        state
            .seek(Millis(0), ServerInstant(5_000))
            .expect("in range");
        state.play(ServerInstant(6_000)).expect("not at end");
        assert_eq!(state.position_at(ServerInstant(7_000)), Millis(1_000));
    }
}
