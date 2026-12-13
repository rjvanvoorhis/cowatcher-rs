//! The client's copy of a room, built from a snapshot and advanced by the
//! server's broadcasts in revision order.
//!
//! Relies on contiguous revisions: every observable revision bump is
//! broadcast as exactly one event, so an update at `revision + 1` applies, one
//! at or below `revision` is stale, and one further ahead is a gap.

use crate::ids::{MemberId, RoomCode};
use crate::media::{MediaFingerprint, MediaItem};
use crate::member::Member;
use crate::room::{ActiveMedia, Revision};
use thiserror::Error;

/// What a client builds its view from (mapped from the server's snapshot).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomViewParts {
    /// The room's code.
    pub code: RoomCode,
    /// This client's own member id.
    pub me: MemberId,
    /// The current host.
    pub host: MemberId,
    /// The revision the snapshot was taken at.
    pub revision: Revision,
    /// Members in join order.
    pub members: Vec<Member>,
    /// Available media.
    pub media: Vec<MediaItem>,
    /// The active item, if any.
    pub active: Option<ActiveMedia>,
}

/// A change the server broadcast, carrying the revision it produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomUpdate {
    /// A member was admitted.
    MemberJoined {
        /// The new member.
        member: Member,
        /// The revision this produced.
        revision: Revision,
    },
    /// A member left; `host` is the host afterwards.
    MemberLeft {
        /// Who left.
        member: MemberId,
        /// The host after the departure.
        host: MemberId,
        /// The revision this produced.
        revision: Revision,
    },
    /// The active item or its playback state changed.
    PlaybackChanged {
        /// The new active item, or none.
        active: Option<ActiveMedia>,
        /// The revision this produced.
        revision: Revision,
    },
}

impl RoomUpdate {
    fn revision(&self) -> Revision {
        match self {
            RoomUpdate::MemberJoined { revision, .. }
            | RoomUpdate::MemberLeft { revision, .. }
            | RoomUpdate::PlaybackChanged { revision, .. } => *revision,
        }
    }
}

/// What [`RoomView::apply`] did with an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// The update was the next revision and changed the view.
    Applied,
    /// The update was not newer than the view; nothing changed.
    Stale,
}

/// Why a view couldn't be built or advanced.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ViewError {
    /// The member isn't in the room.
    #[error("member {0} is not in the room")]
    NotAMember(MemberId),
    /// The member is already in the room.
    #[error("member {0} is already in the room")]
    AlreadyMember(MemberId),
    /// The media isn't one of the room's items.
    #[error("media {0} is not in the room")]
    UnknownMedia(MediaFingerprint),
    /// Revisions were skipped; the caller should resync.
    #[error("expected revision {expected}, got {got}")]
    Gap {
        /// The revision that should have come next.
        expected: Revision,
        /// The revision that arrived.
        got: Revision,
    },
}

/// The client's copy of a room.
///
/// # Examples
///
/// ```
/// use domain::ids::{MemberId, RoomCode};
/// use domain::member::{DisplayName, Member};
/// use domain::room::Revision;
/// use domain::view::{Applied, RoomUpdate, RoomView, RoomViewParts};
///
/// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
/// let bo = Member { id: MemberId(2), name: DisplayName::parse("Bo")? };
/// let mut view = RoomView::new(RoomViewParts {
///     code: RoomCode::parse("K7Q2XM")?,
///     me: MemberId(1),
///     host: MemberId(1),
///     revision: Revision(0),
///     members: vec![ana],
///     media: vec![],
///     active: None,
/// })?;
/// assert!(view.is_host());
///
/// let update = RoomUpdate::MemberJoined { member: bo, revision: Revision(1) };
/// assert_eq!(view.apply(update.clone())?, Applied::Applied);
/// assert_eq!(view.members().len(), 2);
/// assert_eq!(view.revision(), Revision(1));
/// // The same update again is stale.
/// assert_eq!(view.apply(update)?, Applied::Stale);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomView {
    code: RoomCode,
    me: MemberId,
    host: MemberId,
    revision: Revision,
    members: Vec<Member>,
    media: Vec<MediaItem>,
    active: Option<ActiveMedia>,
}

fn check_active(media: &[MediaItem], active: Option<&ActiveMedia>) -> Result<(), ViewError> {
    match active {
        Some(a) if !media.iter().any(|m| m.fingerprint() == a.fingerprint()) => {
            Err(ViewError::UnknownMedia(a.fingerprint().clone()))
        }
        _ => Ok(()),
    }
}

impl RoomView {
    /// Builds a view from a snapshot.
    ///
    /// # Errors
    ///
    /// [`ViewError::NotAMember`] if `me` or `host` isn't in `members`, and
    /// [`ViewError::UnknownMedia`] if the active item isn't one of `media`:
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::Revision;
    /// use domain::view::{RoomView, RoomViewParts, ViewError};
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let result = RoomView::new(RoomViewParts {
    ///     code: RoomCode::parse("K7Q2XM")?,
    ///     me: MemberId(9),
    ///     host: MemberId(1),
    ///     revision: Revision(0),
    ///     members: vec![ana],
    ///     media: vec![],
    ///     active: None,
    /// });
    /// assert_eq!(result, Err(ViewError::NotAMember(MemberId(9))));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn new(parts: RoomViewParts) -> Result<RoomView, ViewError> {
        let is_member = |id: MemberId| parts.members.iter().any(|m| m.id == id);
        if !is_member(parts.me) {
            return Err(ViewError::NotAMember(parts.me));
        }
        if !is_member(parts.host) {
            return Err(ViewError::NotAMember(parts.host));
        }
        check_active(&parts.media, parts.active.as_ref())?;
        Ok(RoomView {
            code: parts.code,
            me: parts.me,
            host: parts.host,
            revision: parts.revision,
            members: parts.members,
            media: parts.media,
            active: parts.active,
        })
    }

    /// Applies `update` if it is the next revision; [`Applied::Stale`]
    /// (unchanged) if it is not newer. On error the view is unchanged.
    ///
    /// # Errors
    ///
    /// [`ViewError::Gap`] if revisions were skipped;
    /// [`ViewError::AlreadyMember`] for a join of a present member;
    /// [`ViewError::NotAMember`] for a departure of an absent member, or a new
    /// host who isn't a remaining member; [`ViewError::UnknownMedia`] for an
    /// active item that isn't listed:
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::Revision;
    /// use domain::view::{RoomUpdate, RoomView, RoomViewParts, ViewError};
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let bo = Member { id: MemberId(2), name: DisplayName::parse("Bo")? };
    /// let mut view = RoomView::new(RoomViewParts {
    ///     code: RoomCode::parse("K7Q2XM")?,
    ///     me: MemberId(1),
    ///     host: MemberId(1),
    ///     revision: Revision(1),
    ///     members: vec![ana],
    ///     media: vec![],
    ///     active: None,
    /// })?;
    /// let before = view.clone();
    ///
    /// let skipped = RoomUpdate::MemberJoined { member: bo, revision: Revision(3) };
    /// assert_eq!(
    ///     view.apply(skipped),
    ///     Err(ViewError::Gap { expected: Revision(2), got: Revision(3) }),
    /// );
    /// assert_eq!(view, before);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn apply(&mut self, update: RoomUpdate) -> Result<Applied, ViewError> {
        let revision = update.revision();
        if revision <= self.revision {
            return Ok(Applied::Stale);
        }
        let expected = Revision(self.revision.0.saturating_add(1));
        if revision != expected {
            return Err(ViewError::Gap {
                expected,
                got: revision,
            });
        }
        // Validate everything first, then mutate.
        match update {
            RoomUpdate::MemberJoined { member, .. } => {
                if self.is_member(member.id) {
                    return Err(ViewError::AlreadyMember(member.id));
                }
                self.members.push(member);
            }
            RoomUpdate::MemberLeft { member, host, .. } => {
                if !self.is_member(member) {
                    return Err(ViewError::NotAMember(member));
                }
                if host == member || !self.is_member(host) {
                    return Err(ViewError::NotAMember(host));
                }
                self.members.retain(|m| m.id != member);
                self.host = host;
            }
            RoomUpdate::PlaybackChanged { active, .. } => {
                check_active(&self.media, active.as_ref())?;
                self.active = active;
            }
        }
        self.revision = revision;
        Ok(Applied::Applied)
    }

    fn is_member(&self, id: MemberId) -> bool {
        self.members.iter().any(|m| m.id == id)
    }

    /// The room's code.
    #[must_use]
    pub fn code(&self) -> &RoomCode {
        &self.code
    }

    /// This client's own member id.
    #[must_use]
    pub fn me(&self) -> MemberId {
        self.me
    }

    /// The current host.
    #[must_use]
    pub fn host(&self) -> MemberId {
        self.host
    }

    /// The latest revision applied.
    #[must_use]
    pub fn revision(&self) -> Revision {
        self.revision
    }

    /// Members in join order.
    #[must_use]
    pub fn members(&self) -> &[Member] {
        &self.members
    }

    /// Available media.
    #[must_use]
    pub fn media(&self) -> &[MediaItem] {
        &self.media
    }

    /// The active item, if any.
    #[must_use]
    pub fn active(&self) -> Option<&ActiveMedia> {
        self.active.as_ref()
    }

    /// Whether this client is the host.
    #[must_use]
    pub fn is_host(&self) -> bool {
        self.me == self.host
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::MediaTitle;
    use crate::member::DisplayName;
    use crate::playback::PlaybackState;
    use crate::time::Millis;

    fn member(id: u64, name: &str) -> Member {
        Member {
            id: MemberId(id),
            name: DisplayName::parse(name).unwrap(),
        }
    }

    fn item(fp: &str) -> MediaItem {
        MediaItem::new(
            MediaFingerprint::parse(fp).unwrap(),
            MediaTitle::parse("Movie").unwrap(),
            Millis(90_000),
        )
        .unwrap()
    }

    fn active(fp: &str) -> ActiveMedia {
        ActiveMedia::new(
            MediaFingerprint::parse(fp).unwrap(),
            PlaybackState::paused(Millis(0), Millis(90_000)).unwrap(),
        )
    }

    fn parts() -> RoomViewParts {
        RoomViewParts {
            code: RoomCode::parse("K7Q2XM").unwrap(),
            me: MemberId(2),
            host: MemberId(1),
            revision: Revision(5),
            members: vec![member(1, "Ana"), member(2, "Bo")],
            media: vec![item("fp1")],
            active: None,
        }
    }

    #[test]
    fn member_left_passes_host() {
        let mut view = RoomView::new(parts()).unwrap();
        let update = RoomUpdate::MemberLeft {
            member: MemberId(1),
            host: MemberId(2),
            revision: Revision(6),
        };
        assert_eq!(view.apply(update), Ok(Applied::Applied));
        assert_eq!(view.host(), MemberId(2));
        assert!(view.is_host());
        assert_eq!(view.members().len(), 1);
        assert_eq!(view.revision(), Revision(6));
    }

    #[test]
    fn member_left_unknown_member() {
        let mut view = RoomView::new(parts()).unwrap();
        let before = view.clone();
        let update = RoomUpdate::MemberLeft {
            member: MemberId(7),
            host: MemberId(1),
            revision: Revision(6),
        };
        assert_eq!(view.apply(update), Err(ViewError::NotAMember(MemberId(7))));
        assert_eq!(view, before);
    }

    #[test]
    fn member_left_with_non_member_host() {
        let mut view = RoomView::new(parts()).unwrap();
        let before = view.clone();
        let update = RoomUpdate::MemberLeft {
            member: MemberId(2),
            host: MemberId(9),
            revision: Revision(6),
        };
        assert_eq!(view.apply(update), Err(ViewError::NotAMember(MemberId(9))));
        assert_eq!(view, before);
    }

    #[test]
    fn member_left_naming_the_leaver_as_host() {
        let mut view = RoomView::new(parts()).unwrap();
        let before = view.clone();
        let update = RoomUpdate::MemberLeft {
            member: MemberId(1),
            host: MemberId(1),
            revision: Revision(6),
        };
        assert_eq!(view.apply(update), Err(ViewError::NotAMember(MemberId(1))));
        assert_eq!(view, before);
    }

    #[test]
    fn duplicate_join() {
        let mut view = RoomView::new(parts()).unwrap();
        let before = view.clone();
        let update = RoomUpdate::MemberJoined {
            member: member(2, "Bo"),
            revision: Revision(6),
        };
        assert_eq!(
            view.apply(update),
            Err(ViewError::AlreadyMember(MemberId(2)))
        );
        assert_eq!(view, before);
    }

    #[test]
    fn playback_changed_unknown_fingerprint() {
        let mut view = RoomView::new(parts()).unwrap();
        let before = view.clone();
        let update = RoomUpdate::PlaybackChanged {
            active: Some(active("nope")),
            revision: Revision(6),
        };
        assert_eq!(
            view.apply(update),
            Err(ViewError::UnknownMedia(
                MediaFingerprint::parse("nope").unwrap()
            ))
        );
        assert_eq!(view, before);
    }

    #[test]
    fn playback_changed_sets_then_clears() {
        let mut view = RoomView::new(parts()).unwrap();
        let set = RoomUpdate::PlaybackChanged {
            active: Some(active("fp1")),
            revision: Revision(6),
        };
        assert_eq!(view.apply(set), Ok(Applied::Applied));
        assert!(view.active().is_some());
        let clear = RoomUpdate::PlaybackChanged {
            active: None,
            revision: Revision(7),
        };
        assert_eq!(view.apply(clear), Ok(Applied::Applied));
        assert!(view.active().is_none());
    }

    #[test]
    fn new_with_unlisted_active() {
        let mut p = parts();
        p.active = Some(active("nope"));
        assert_eq!(
            RoomView::new(p),
            Err(ViewError::UnknownMedia(
                MediaFingerprint::parse("nope").unwrap()
            ))
        );
    }

    #[test]
    fn new_with_non_member_host() {
        let mut p = parts();
        p.host = MemberId(9);
        assert_eq!(RoomView::new(p), Err(ViewError::NotAMember(MemberId(9))));
    }
}
