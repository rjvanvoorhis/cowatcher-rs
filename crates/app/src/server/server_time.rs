//! Use case: answer a time-sync ping with the server clock.

use super::ports::ServerClock;
use domain::time::ServerInstant;

/// Answers time-sync pings with the server clock.
pub struct ServerTime<C> {
    clock: C,
}

impl<C: ServerClock> ServerTime<C> {
    /// Wires the use case to the clock.
    pub fn new(clock: C) -> Self {
        ServerTime { clock }
    }

    /// The server's current time.
    ///
    /// # Examples
    ///
    /// ```
    /// use app::server::server_time::ServerTime;
    /// use app::testing::ManualClock;
    /// use domain::time::{Millis, ServerInstant};
    /// use std::sync::Arc;
    ///
    /// let clock = Arc::new(ManualClock::new(ServerInstant(50_000)));
    /// let time = ServerTime::new(clock.clone());
    /// assert_eq!(time.execute(), ServerInstant(50_000));
    /// clock.advance(Millis(5));
    /// assert_eq!(time.execute(), ServerInstant(50_005));
    /// ```
    #[must_use]
    pub fn execute(&self) -> ServerInstant {
        self.clock.now()
    }
}
