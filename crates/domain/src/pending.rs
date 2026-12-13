//! This client's requests the server hasn't fully answered yet. The server
//! replies to each connection's requests in order, exactly once, and an
//! accepted change reaches the client as a broadcast after the reply.

use crate::room::Revision;

/// Counts unanswered requests and remembers the highest revision an
/// accepted request produced.
///
/// # Examples
///
/// ```
/// use domain::pending::PendingRequests;
/// use domain::room::Revision;
///
/// let mut pending = PendingRequests::new();
/// pending.sent();
/// pending.accepted(Revision(6));
/// assert!(!pending.is_settled(Revision(5)));
/// assert!(pending.is_settled(Revision(6)));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingRequests {
    outstanding: usize,
    settle_at: Revision,
}

impl PendingRequests {
    /// Nothing outstanding.
    #[must_use]
    pub const fn new() -> Self {
        PendingRequests {
            outstanding: 0,
            settle_at: Revision(0),
        }
    }

    /// A request was sent.
    pub fn sent(&mut self) {
        self.outstanding = self.outstanding.saturating_add(1);
    }

    /// The server accepted a request, producing (or confirming) `revision`.
    pub fn accepted(&mut self, revision: Revision) {
        self.outstanding = self.outstanding.saturating_sub(1);
        self.settle_at = self.settle_at.max(revision);
    }

    /// The server refused a request.
    pub fn rejected(&mut self) {
        self.outstanding = self.outstanding.saturating_sub(1);
    }

    /// No request unanswered, and the view has reached every accepted revision.
    #[must_use]
    pub fn is_settled(&self, view: Revision) -> bool {
        self.outstanding == 0 && view >= self.settle_at
    }

    /// How many requests are unanswered.
    #[must_use]
    pub fn outstanding(&self) -> usize {
        self.outstanding
    }
}

impl Default for PendingRequests {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy)]
    enum Op {
        Sent,
        Accepted(u64),
        Rejected,
    }
    use Op::{Accepted, Rejected, Sent};

    fn run(ops: &[Op]) -> PendingRequests {
        let mut p = PendingRequests::new();
        for op in ops {
            match *op {
                Sent => p.sent(),
                Accepted(r) => p.accepted(Revision(r)),
                Rejected => p.rejected(),
            }
        }
        p
    }

    #[test]
    fn settled_table() {
        // (name, ops, view, settled)
        let rows: Vec<(&str, Vec<Op>, u64, bool)> = vec![
            ("nothing sent", vec![], 0, true),
            ("sent, unanswered", vec![Sent], 5, false),
            (
                "accepted, view one behind",
                vec![Sent, Accepted(6)],
                5,
                false,
            ),
            ("accepted, view at it", vec![Sent, Accepted(6)], 6, true),
            ("accepted, view past it", vec![Sent, Accepted(6)], 7, true),
            ("accepted no-op", vec![Sent, Accepted(5)], 5, true),
            ("rejected", vec![Sent, Rejected], 5, true),
            (
                "two sent, one answered",
                vec![Sent, Sent, Accepted(6)],
                6,
                false,
            ),
            (
                "keeps highest, view 6",
                vec![Sent, Sent, Accepted(7), Accepted(6)],
                6,
                false,
            ),
            (
                "keeps highest, view 7",
                vec![Sent, Sent, Accepted(7), Accepted(6)],
                7,
                true,
            ),
        ];
        for (name, ops, view, settled) in rows {
            assert_eq!(run(&ops).is_settled(Revision(view)), settled, "{name}");
        }
    }

    #[test]
    fn stray_reply_does_not_underflow() {
        let p = run(&[Accepted(3), Sent]);
        assert!(!p.is_settled(Revision(5)));
        assert_eq!(p.outstanding(), 1);
    }
}
