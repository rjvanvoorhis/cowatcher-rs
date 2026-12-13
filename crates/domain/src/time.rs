//! Time values: media positions and clock readings, all integer milliseconds.
//!
//! Each clock gets its own type so readings from different clocks can't be
//! mixed by accident. A media position ([`Millis`]) is not a clock reading at
//! all: it is an offset from the start of the media.

use std::fmt;

/// A media position or length, in milliseconds from the start of the media.
///
/// # Examples
///
/// ```
/// use domain::time::Millis;
///
/// assert_eq!(Millis(1_500).saturating_add(Millis(500)), Millis(2_000));
/// assert_eq!(Millis(u64::MAX).saturating_add(Millis(1)), Millis(u64::MAX));
/// assert_eq!(Millis(90_000).to_string(), "90000ms");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Millis(pub u64);

impl Millis {
    /// The distance between two positions, whichever is larger.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::time::Millis;
    ///
    /// assert_eq!(Millis(10_400).abs_diff(Millis(10_000)), Millis(400));
    /// assert_eq!(Millis(10_000).abs_diff(Millis(10_400)), Millis(400));
    /// ```
    #[must_use]
    pub const fn abs_diff(self, other: Millis) -> Millis {
        Millis(self.0.abs_diff(other.0))
    }

    /// Adds two lengths, stopping at `u64::MAX` instead of overflowing.
    #[must_use]
    pub const fn saturating_add(self, other: Millis) -> Millis {
        Millis(self.0.saturating_add(other.0))
    }
}

impl fmt::Display for Millis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}ms", self.0)
    }
}

/// A reading of the server's clock, in milliseconds.
///
/// Only comparable with other `ServerInstant`s. A client's own clock readings
/// are a different type, converted through a clock-offset estimate.
///
/// ```compile_fail
/// use domain::time::{Millis, ServerInstant};
///
/// // A media position is not a clock reading.
/// let _ = ServerInstant(10_000).saturating_since(Millis(4_000));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ServerInstant(pub u64);

impl ServerInstant {
    /// Time elapsed from `earlier` to `self`; zero if `earlier` is actually
    /// later.
    ///
    /// Zero rather than an error, because a client's estimate of server time
    /// can briefly lag a server-stamped instant; "no time has passed yet" is
    /// the right reading of that.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::time::{Millis, ServerInstant};
    ///
    /// assert_eq!(ServerInstant(10_000).saturating_since(ServerInstant(4_000)), Millis(6_000));
    /// assert_eq!(ServerInstant(4_000).saturating_since(ServerInstant(10_000)), Millis(0));
    /// ```
    #[must_use]
    pub const fn saturating_since(self, earlier: ServerInstant) -> Millis {
        Millis(self.0.saturating_sub(earlier.0))
    }
}

/// A reading of this client's monotonic clock, in milliseconds.
///
/// Only comparable with other `LocalInstant`s. Server readings are a
/// different type, converted through a
/// [`ClockOffset`](crate::clock::ClockOffset).
///
/// ```compile_fail
/// use domain::time::{LocalInstant, ServerInstant};
///
/// // The two clocks don't mix.
/// let _ = LocalInstant(1) == ServerInstant(1);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LocalInstant(pub u64);

impl LocalInstant {
    /// Time elapsed from `earlier` to `self`; zero if `earlier` is actually
    /// later.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::time::{LocalInstant, Millis};
    ///
    /// assert_eq!(LocalInstant(10_000).saturating_since(LocalInstant(4_000)), Millis(6_000));
    /// assert_eq!(LocalInstant(4_000).saturating_since(LocalInstant(10_000)), Millis(0));
    /// ```
    #[must_use]
    pub const fn saturating_since(self, earlier: LocalInstant) -> Millis {
        Millis(self.0.saturating_sub(earlier.0))
    }
}
