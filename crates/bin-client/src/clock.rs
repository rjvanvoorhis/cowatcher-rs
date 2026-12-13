//! Production client clock.

use app::client::ports::LocalClock;
use domain::time::LocalInstant;
use std::time::Instant;

/// Milliseconds since the client started: monotonic, so ping samples never
/// run backwards with wall-clock adjustments.
#[derive(Debug)]
pub struct MonotonicLocalClock {
    start: Instant,
}

impl MonotonicLocalClock {
    #[must_use]
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Default for MonotonicLocalClock {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalClock for MonotonicLocalClock {
    fn now(&self) -> LocalInstant {
        LocalInstant(u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_never_go_backwards() {
        let clock = MonotonicLocalClock::new();
        let first = clock.now();
        let second = clock.now();
        assert!(second >= first);
    }
}
