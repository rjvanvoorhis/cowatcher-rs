//! Production server clock.

use app::server::ports::ServerClock;
use domain::time::ServerInstant;
use std::time::Instant;

/// Milliseconds since the server started: monotonic, so `Playing` anchors
/// never jump with wall-clock adjustments.
#[derive(Debug)]
pub struct MonotonicClock {
    start: Instant,
}

impl MonotonicClock {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl ServerClock for MonotonicClock {
    fn now(&self) -> ServerInstant {
        ServerInstant(u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_never_go_backwards() {
        let clock = MonotonicClock::new();
        let first = clock.now();
        let second = clock.now();
        assert!(second >= first);
    }
}
