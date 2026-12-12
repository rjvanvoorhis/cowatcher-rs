//! Clock-offset estimation from NTP-style ping samples.
//!
//! The server's clock and a client's clock are unrelated. A client pings the
//! server, notes when it sent and received, and the server stamps its own
//! reading; [`ClockOffset`] turns the best such samples into a `server - local`
//! estimate.

use crate::time::{LocalInstant, Millis, ServerInstant};
use thiserror::Error;

/// Why a [`TimeSample`] could not be built.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ClockError {
    /// The reply is stamped earlier than the ping.
    #[error("reply received at {}ms, before the ping was sent at {}ms", .received.0, .sent.0)]
    ReceivedBeforeSent {
        /// When the ping was sent.
        sent: LocalInstant,
        /// When the reply arrived.
        received: LocalInstant,
    },
}

/// One ping/pong: local send time, the server's stamp, local receive time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSample {
    sent: LocalInstant,
    server: ServerInstant,
    received: LocalInstant,
}

impl TimeSample {
    /// Builds a sample.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::clock::{ClockError, ClockOffset, TimeSample};
    /// use domain::time::{LocalInstant, Millis, ServerInstant};
    ///
    /// let sample = TimeSample::new(LocalInstant(1_000), ServerInstant(50_120), LocalInstant(1_200))?;
    /// assert_eq!(sample.round_trip(), Millis(200));
    /// let offset = ClockOffset::from_sample(&sample);
    /// assert_eq!(offset.offset_ms(), 49_020);
    /// assert_eq!(offset.uncertainty(), Millis(100));
    /// assert_eq!(offset.to_server(LocalInstant(1_100)), ServerInstant(50_120));
    /// assert_eq!(offset.to_local(ServerInstant(50_120)), LocalInstant(1_100));
    ///
    /// let bad = TimeSample::new(LocalInstant(1_200), ServerInstant(50_120), LocalInstant(1_000));
    /// assert!(matches!(bad, Err(ClockError::ReceivedBeforeSent { .. })));
    /// # Ok::<(), ClockError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`ClockError::ReceivedBeforeSent`] if `received < sent`.
    pub fn new(
        sent: LocalInstant,
        server: ServerInstant,
        received: LocalInstant,
    ) -> Result<Self, ClockError> {
        if received < sent {
            return Err(ClockError::ReceivedBeforeSent { sent, received });
        }
        Ok(TimeSample {
            sent,
            server,
            received,
        })
    }

    /// Time from sending the ping to receiving the reply.
    #[must_use]
    pub fn round_trip(&self) -> Millis {
        self.received.saturating_since(self.sent)
    }
}

/// Estimated `server - local` offset, and how far off it may be.
///
/// ```compile_fail
/// use domain::clock::ClockOffset;
/// use domain::time::Millis;
///
/// let _ = ClockOffset { offset_ms: 1, uncertainty: Millis(0) };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockOffset {
    offset_ms: i64,
    uncertainty: Millis,
}

fn clamp_i64(x: i128) -> i64 {
    let clamped = x.clamp(i128::from(i64::MIN), i128::from(i64::MAX));
    // Cannot fail: the value was just clamped into `i64`'s range.
    i64::try_from(clamped).unwrap_or(0)
}

fn clamp_u64(x: i128) -> u64 {
    let clamped = x.clamp(0, i128::from(u64::MAX));
    // Cannot fail: the value was just clamped into `u64`'s range.
    u64::try_from(clamped).unwrap_or(0)
}

impl ClockOffset {
    /// The offset one sample implies (Cristian's algorithm): the server stamp
    /// minus the midpoint of send and receive; uncertainty is half the round
    /// trip, rounded up.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::clock::{ClockError, ClockOffset, TimeSample};
    /// use domain::time::{LocalInstant, Millis, ServerInstant};
    ///
    /// let s = TimeSample::new(LocalInstant(1_000), ServerInstant(5_000), LocalInstant(1_201))?;
    /// let offset = ClockOffset::from_sample(&s);
    /// assert_eq!(offset.offset_ms(), 3_900);
    /// assert_eq!(offset.uncertainty(), Millis(101));
    /// # Ok::<(), ClockError>(())
    /// ```
    #[must_use]
    pub fn from_sample(sample: &TimeSample) -> ClockOffset {
        let rtt = sample.round_trip().0;
        let midpoint = i128::from(sample.sent.0) + i128::from(rtt / 2);
        ClockOffset {
            offset_ms: clamp_i64(i128::from(sample.server.0) - midpoint),
            uncertainty: Millis(rtt - rtt / 2),
        }
    }

    /// The offset of the lowest-round-trip sample; on a tie the later one in
    /// the slice. `None` if there are no samples.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::clock::ClockOffset;
    ///
    /// assert_eq!(ClockOffset::estimate(&[]), None);
    /// ```
    #[must_use]
    pub fn estimate(samples: &[TimeSample]) -> Option<ClockOffset> {
        // `min_by_key` keeps the first of equal minimums; reversing makes
        // that the later sample.
        samples
            .iter()
            .rev()
            .min_by_key(|s| s.round_trip())
            .map(ClockOffset::from_sample)
    }

    /// Estimated `server - local`, in milliseconds.
    #[must_use]
    pub fn offset_ms(&self) -> i64 {
        self.offset_ms
    }

    /// How far off the estimate may be.
    #[must_use]
    pub fn uncertainty(&self) -> Millis {
        self.uncertainty
    }

    /// Converts a local reading to server time; saturates at 0 and `u64::MAX`.
    #[must_use]
    pub fn to_server(&self, local: LocalInstant) -> ServerInstant {
        ServerInstant(clamp_u64(i128::from(local.0) + i128::from(self.offset_ms)))
    }

    /// Converts a server reading to local time; saturates at 0 and `u64::MAX`.
    #[must_use]
    pub fn to_local(&self, server: ServerInstant) -> LocalInstant {
        LocalInstant(clamp_u64(i128::from(server.0) - i128::from(self.offset_ms)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(sent: u64, server: u64, received: u64) -> TimeSample {
        TimeSample::new(
            LocalInstant(sent),
            ServerInstant(server),
            LocalInstant(received),
        )
        .unwrap()
    }

    #[test]
    fn odd_round_trip() {
        let o = ClockOffset::from_sample(&sample(1_000, 5_000, 1_201));
        assert_eq!((o.offset_ms(), o.uncertainty()), (3_900, Millis(101)));
    }

    #[test]
    fn zero_round_trip() {
        let o = ClockOffset::from_sample(&sample(7, 100, 7));
        assert_eq!((o.offset_ms(), o.uncertainty()), (93, Millis(0)));
    }

    #[test]
    fn server_behind() {
        let o = ClockOffset::from_sample(&sample(10_000, 500, 10_000));
        assert_eq!(o.offset_ms(), -9_500);
        assert_eq!(o.to_server(LocalInstant(0)), ServerInstant(0));
    }

    #[test]
    fn picks_lowest_rtt() {
        let samples = [
            sample(0, 1_000, 300),
            sample(0, 2_000, 80),
            sample(0, 3_000, 120),
        ];
        assert_eq!(
            ClockOffset::estimate(&samples),
            Some(ClockOffset::from_sample(&samples[1]))
        );
    }

    #[test]
    fn tie_later_wins() {
        // Both rtt 50, midpoint 25: offsets 10 and 20.
        let samples = [sample(0, 35, 50), sample(0, 45, 50)];
        let o = ClockOffset::estimate(&samples).unwrap();
        assert_eq!(o.offset_ms(), 20);
    }

    #[test]
    fn huge_values() {
        let o = ClockOffset::from_sample(&sample(0, u64::MAX, 0));
        assert_eq!(o.offset_ms(), i64::MAX);
        assert_eq!(o.to_server(LocalInstant(u64::MAX)), ServerInstant(u64::MAX));
    }
}
