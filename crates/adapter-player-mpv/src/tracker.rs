//! The pure mpv-event to `PlayerEvent` state machine.

use crate::ipc::MpvEvent;
use domain::echo::PlayerEvent;
use domain::time::Millis;

#[derive(Debug, Default)]
pub(crate) struct Tracker {
    paused: Option<bool>,
    seek_seen: bool,
    generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    None,
    Emit(PlayerEvent),
    QueryLanding { generation: u64 },
}

impl Tracker {
    pub(crate) fn on_event(&mut self, event: &MpvEvent) -> Action {
        match event {
            MpvEvent::PauseChanged(now) => match self.paused.replace(*now) {
                // The first value is observe_property's initial report, not a change.
                Some(before) if before != *now => Action::Emit(if *now {
                    PlayerEvent::Paused
                } else {
                    PlayerEvent::Resumed
                }),
                _ => Action::None,
            },
            MpvEvent::Seek => {
                self.generation += 1;
                self.seek_seen = true;
                Action::None
            }
            MpvEvent::PlaybackRestart if self.seek_seen => {
                self.seek_seen = false;
                Action::QueryLanding {
                    generation: self.generation,
                }
            }
            // A new file: forget any seek and invalidate landing queries in flight.
            MpvEvent::StartFile => {
                self.generation += 1;
                self.seek_seen = false;
                Action::None
            }
            MpvEvent::PlaybackRestart
            | MpvEvent::FileLoaded
            | MpvEvent::EndFile { .. }
            | MpvEvent::Other => Action::None,
        }
    }

    /// The answer to a landing query: `Seeked` unless a newer seek or file made it stale.
    pub(crate) fn landed(&self, generation: u64, to: Millis) -> Option<PlayerEvent> {
        (generation == self.generation).then_some(PlayerEvent::Seeked { to })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_pause_report_is_not_a_change() {
        let mut t = Tracker::default();
        assert_eq!(t.on_event(&MpvEvent::PauseChanged(true)), Action::None);
        assert_eq!(
            t.on_event(&MpvEvent::PauseChanged(false)),
            Action::Emit(PlayerEvent::Resumed)
        );
        assert_eq!(t.on_event(&MpvEvent::PauseChanged(false)), Action::None);
        assert_eq!(
            t.on_event(&MpvEvent::PauseChanged(true)),
            Action::Emit(PlayerEvent::Paused)
        );
    }

    #[test]
    fn seek_then_restart_queries_landing() {
        let mut t = Tracker::default();
        assert_eq!(t.on_event(&MpvEvent::Seek), Action::None);
        assert_eq!(
            t.on_event(&MpvEvent::PlaybackRestart),
            Action::QueryLanding { generation: 1 }
        );
        assert_eq!(
            t.landed(1, Millis(6_400)),
            Some(PlayerEvent::Seeked { to: Millis(6_400) })
        );
    }

    #[test]
    fn a_load_emits_nothing() {
        let mut t = Tracker::default();
        for e in [
            MpvEvent::StartFile,
            MpvEvent::FileLoaded,
            MpvEvent::PlaybackRestart,
        ] {
            assert_eq!(t.on_event(&e), Action::None);
        }
    }

    #[test]
    fn keyboard_burst_collapses_into_one_seek() {
        let mut t = Tracker {
            paused: Some(false),
            ..Tracker::default()
        };
        assert_eq!(t.on_event(&MpvEvent::Seek), Action::None);
        assert_eq!(
            t.on_event(&MpvEvent::PlaybackRestart),
            Action::QueryLanding { generation: 1 }
        );
        assert_eq!(t.on_event(&MpvEvent::Seek), Action::None);
        assert_eq!(
            t.on_event(&MpvEvent::PauseChanged(true)),
            Action::Emit(PlayerEvent::Paused)
        );
        assert_eq!(
            t.on_event(&MpvEvent::PlaybackRestart),
            Action::QueryLanding { generation: 2 }
        );
        assert_eq!(t.landed(1, Millis(1)), None);
        assert_eq!(
            t.landed(2, Millis(9_960)),
            Some(PlayerEvent::Seeked { to: Millis(9_960) })
        );
    }

    #[test]
    fn a_new_file_invalidates_a_pending_landing() {
        let mut t = Tracker::default();
        t.on_event(&MpvEvent::Seek);
        assert_eq!(
            t.on_event(&MpvEvent::PlaybackRestart),
            Action::QueryLanding { generation: 1 }
        );
        assert_eq!(t.on_event(&MpvEvent::StartFile), Action::None);
        assert_eq!(t.landed(1, Millis(1)), None);
        assert_eq!(t.on_event(&MpvEvent::PlaybackRestart), Action::None);
    }
}
