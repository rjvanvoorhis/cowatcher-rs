//! The client's copy of a room, built from a snapshot and advanced by the
//! server's broadcasts in revision order.
//!
//! Relies on contiguous revisions: every observable revision bump is
//! broadcast as exactly one event, so an update at `revision + 1` applies, one
//! at or below `revision` is stale, and one further ahead is a gap.

use crate::chat::{CHAT_HISTORY_CAPACITY, ChatMessage};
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
    /// Members whose connection is down, in join order.
    pub disconnected: Vec<MemberId>,
    /// Available media.
    pub media: Vec<MediaItem>,
    /// The active item, if any.
    pub active: Option<ActiveMedia>,
    /// Chat messages, oldest first.
    pub chat: Vec<ChatMessage>,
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
    /// A member's connection dropped; the server holds their seat.
    MemberDisconnected {
        /// Who dropped.
        member: MemberId,
        /// The revision this produced.
        revision: Revision,
    },
    /// A member with a held seat reconnected.
    MemberReconnected {
        /// Who came back.
        member: MemberId,
        /// The revision this produced.
        revision: Revision,
    },
    /// The host added a media item (appended to the room's list).
    MediaAdded {
        /// The new item.
        item: MediaItem,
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
            | RoomUpdate::MemberDisconnected { revision, .. }
            | RoomUpdate::MemberReconnected { revision, .. }
            | RoomUpdate::MediaAdded { revision, .. }
            | RoomUpdate::PlaybackChanged { revision, .. } => *revision,
        }
    }
}

/// What [`RoomView::apply`] did with an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// The update changed the view.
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
    /// The media item is already in the room.
    #[error("media {0} is already in the room")]
    DuplicateMedia(MediaFingerprint),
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
///     disconnected: vec![],
///     media: vec![],
///     active: None,
///     chat: vec![],
/// })?;
/// assert!(view.is_host());
///
/// let update = RoomUpdate::MemberJoined { member: bo, revision: Revision(1) };
/// assert_eq!(view.apply(update.clone())?, Applied::Applied);
/// assert_eq!(view.members().len(), 2);
/// assert_eq!(view.revision(), Revision(1));
/// // The same update again is stale.
/// assert_eq!(view.apply(update)?, Applied::Stale);
///
/// // A dropped member keeps their seat, marked disconnected, until they return.
/// let drop = RoomUpdate::MemberDisconnected { member: MemberId(2), revision: Revision(2) };
/// assert_eq!(view.apply(drop)?, Applied::Applied);
/// assert!(!view.is_connected(MemberId(2)));
/// let back = RoomUpdate::MemberReconnected { member: MemberId(2), revision: Revision(3) };
/// assert_eq!(view.apply(back)?, Applied::Applied);
/// assert!(view.is_connected(MemberId(2)));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomView {
    code: RoomCode,
    me: MemberId,
    host: MemberId,
    revision: Revision,
    members: Vec<Member>,
    disconnected: Vec<MemberId>,
    media: Vec<MediaItem>,
    active: Option<ActiveMedia>,
    chat: Vec<ChatMessage>,
}

/// Keeps only the newest `CHAT_HISTORY_CAPACITY` messages.
fn trim_chat(chat: &mut Vec<ChatMessage>) {
    let excess = chat.len().saturating_sub(CHAT_HISTORY_CAPACITY.get());
    chat.drain(..excess);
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
    /// [`ViewError::NotAMember`] if `me`, `host` or a disconnected id isn't in
    /// `members`, and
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
    ///     disconnected: vec![],
    ///     media: vec![],
    ///     active: None,
    ///     chat: vec![],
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
        if let Some(id) = parts.disconnected.iter().find(|id| !is_member(**id)) {
            return Err(ViewError::NotAMember(*id));
        }
        check_active(&parts.media, parts.active.as_ref())?;
        let mut chat = parts.chat;
        trim_chat(&mut chat);
        Ok(RoomView {
            code: parts.code,
            me: parts.me,
            host: parts.host,
            revision: parts.revision,
            members: parts.members,
            disconnected: parts.disconnected,
            media: parts.media,
            active: parts.active,
            chat,
        })
    }

    /// Applies `update` if it is the next revision; [`Applied::Stale`]
    /// (unchanged) if it is not newer. On error the view is unchanged.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::playback::PlaybackState;
    /// use domain::room::{ActiveMedia, Revision};
    /// use domain::time::Millis;
    /// use domain::view::{Applied, RoomUpdate, RoomView, RoomViewParts};
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let mut view = RoomView::new(RoomViewParts {
    ///     code: RoomCode::parse("K7Q2XM")?,
    ///     me: MemberId(1),
    ///     host: MemberId(1),
    ///     revision: Revision(0),
    ///     members: vec![ana],
    ///     disconnected: vec![],
    ///     media: vec![],
    ///     active: None,
    ///     chat: vec![],
    /// })?;
    /// let fp = MediaFingerprint::parse("a")?;
    /// let duration = Millis(90_000);
    /// let item = MediaItem::new(fp.clone(), MediaTitle::parse("A")?, duration)?;
    ///
    /// let added = RoomUpdate::MediaAdded { item: item.clone(), revision: Revision(1) };
    /// assert_eq!(view.apply(added), Ok(Applied::Applied));
    /// assert_eq!(view.media(), std::slice::from_ref(&item));
    ///
    /// // The item could only become active once added.
    /// let active = ActiveMedia::new(fp, PlaybackState::paused(Millis(0), duration)?);
    /// let changed = RoomUpdate::PlaybackChanged { active: Some(active), revision: Revision(2) };
    /// assert_eq!(view.apply(changed), Ok(Applied::Applied));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`ViewError::Gap`] if revisions were skipped;
    /// [`ViewError::AlreadyMember`] for a join of a present member;
    /// [`ViewError::NotAMember`] for a departure of an absent member, or a new
    /// host who isn't a remaining member; [`ViewError::UnknownMedia`] for an
    /// active item that isn't listed; [`ViewError::DuplicateMedia`] for an
    /// item already listed:
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::Revision;
    /// use domain::time::Millis;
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
    ///     disconnected: vec![],
    ///     media: vec![],
    ///     active: None,
    ///     chat: vec![],
    /// })?;
    /// let before = view.clone();
    ///
    /// let skipped = RoomUpdate::MemberJoined { member: bo, revision: Revision(3) };
    /// assert_eq!(
    ///     view.apply(skipped),
    ///     Err(ViewError::Gap { expected: Revision(2), got: Revision(3) }),
    /// );
    /// assert_eq!(view, before);
    ///
    /// let item = MediaItem::new(MediaFingerprint::parse("a")?, MediaTitle::parse("A")?, Millis(1))?;
    /// view.apply(RoomUpdate::MediaAdded { item: item.clone(), revision: Revision(2) })?;
    /// let before = view.clone();
    /// assert_eq!(
    ///     view.apply(RoomUpdate::MediaAdded { item: item.clone(), revision: Revision(3) }),
    ///     Err(ViewError::DuplicateMedia(item.fingerprint().clone())),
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
                self.disconnected.retain(|id| *id != member);
                self.host = host;
            }
            RoomUpdate::MemberDisconnected { member, .. } => {
                if !self.is_member(member) {
                    return Err(ViewError::NotAMember(member));
                }
                if !self.disconnected.contains(&member) {
                    self.disconnected.push(member);
                }
            }
            RoomUpdate::MemberReconnected { member, .. } => {
                if !self.is_member(member) {
                    return Err(ViewError::NotAMember(member));
                }
                self.disconnected.retain(|id| *id != member);
            }
            RoomUpdate::MediaAdded { item, .. } => {
                if self
                    .media
                    .iter()
                    .any(|m| m.fingerprint() == item.fingerprint())
                {
                    return Err(ViewError::DuplicateMedia(item.fingerprint().clone()));
                }
                self.media.push(item);
            }
            RoomUpdate::PlaybackChanged { active, .. } => {
                check_active(&self.media, active.as_ref())?;
                self.active = active;
            }
        }
        self.revision = revision;
        Ok(Applied::Applied)
    }

    /// Adds a chat message the server broadcast. Chat has no revision: a
    /// message whose seq is not after the last kept one is `Stale` (unchanged).
    /// Keeps the newest `CHAT_HISTORY_CAPACITY` messages. Never touches the
    /// revision.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::chat::{ChatMessage, ChatSeq, ChatText};
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::Revision;
    /// use domain::time::ServerInstant;
    /// use domain::view::{Applied, RoomView, RoomViewParts};
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let mut view = RoomView::new(RoomViewParts {
    ///     code: RoomCode::parse("K7Q2XM")?,
    ///     me: MemberId(1),
    ///     host: MemberId(1),
    ///     revision: Revision(3),
    ///     members: vec![ana],
    ///     disconnected: vec![],
    ///     media: vec![],
    ///     active: None,
    ///     chat: vec![],
    /// })?;
    /// let message = ChatMessage {
    ///     seq: ChatSeq(1),
    ///     author: MemberId(1),
    ///     author_name: DisplayName::parse("Ana")?,
    ///     text: ChatText::parse("hi")?,
    ///     sent_at: ServerInstant(1_000),
    /// };
    /// assert_eq!(view.receive_chat(message.clone()), Applied::Applied);
    /// assert_eq!(view.receive_chat(message), Applied::Stale);
    /// assert_eq!(view.chat().len(), 1);
    /// assert_eq!(view.revision(), Revision(3));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn receive_chat(&mut self, message: ChatMessage) -> Applied {
        if self.chat.last().is_some_and(|last| message.seq <= last.seq) {
            return Applied::Stale;
        }
        self.chat.push(message);
        trim_chat(&mut self.chat);
        Applied::Applied
    }

    /// Chat messages, oldest first.
    #[must_use]
    pub fn chat(&self) -> &[ChatMessage] {
        &self.chat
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

    /// Members whose connection is down, in join order of disconnection.
    #[must_use]
    pub fn disconnected(&self) -> &[MemberId] {
        &self.disconnected
    }

    /// Whether `id` is a member whose connection is up; `false` for
    /// non-members.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::Revision;
    /// use domain::view::{RoomView, RoomViewParts};
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let bo = Member { id: MemberId(2), name: DisplayName::parse("Bo")? };
    /// let view = RoomView::new(RoomViewParts {
    ///     code: RoomCode::parse("K7Q2XM")?,
    ///     me: MemberId(1),
    ///     host: MemberId(1),
    ///     revision: Revision(0),
    ///     members: vec![ana, bo],
    ///     disconnected: vec![MemberId(2)],
    ///     media: vec![],
    ///     active: None,
    ///     chat: vec![],
    /// })?;
    /// assert!(view.is_connected(MemberId(1)));
    /// assert!(!view.is_connected(MemberId(2)));
    /// assert!(!view.is_connected(MemberId(9)));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn is_connected(&self, id: MemberId) -> bool {
        self.is_member(id) && !self.disconnected.contains(&id)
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
    use crate::chat::{ChatSeq, ChatText};
    use crate::media::MediaTitle;
    use crate::member::DisplayName;
    use crate::playback::PlaybackState;
    use crate::time::{Millis, ServerInstant};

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
            disconnected: vec![],
            media: vec![item("fp1")],
            active: None,
            chat: vec![],
        }
    }

    fn chat_message(seq: u64) -> ChatMessage {
        ChatMessage {
            seq: ChatSeq(seq),
            author: MemberId(1),
            author_name: DisplayName::parse("Ana").unwrap(),
            text: ChatText::parse("x").unwrap(),
            sent_at: ServerInstant(0),
        }
    }

    #[test]
    fn chat_is_capped() {
        let mut p = parts();
        p.chat = (1..=501).map(chat_message).collect();
        let mut view = RoomView::new(p).unwrap();
        assert_eq!(view.chat().len(), 500);
        assert_eq!(view.chat()[0].seq, ChatSeq(2));
        assert_eq!(view.receive_chat(chat_message(502)), Applied::Applied);
        assert_eq!(view.chat().len(), 500);
        assert_eq!(view.chat()[0].seq, ChatSeq(3));
        assert_eq!(view.chat()[499].seq, ChatSeq(502));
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
    fn new_with_unknown_disconnected_id() {
        let mut p = parts();
        p.disconnected = vec![MemberId(9)];
        assert_eq!(RoomView::new(p), Err(ViewError::NotAMember(MemberId(9))));
    }

    #[test]
    fn disconnect_of_a_non_member() {
        let mut view = RoomView::new(parts()).unwrap();
        let before = view.clone();
        let update = RoomUpdate::MemberDisconnected {
            member: MemberId(9),
            revision: Revision(6),
        };
        assert_eq!(view.apply(update), Err(ViewError::NotAMember(MemberId(9))));
        assert_eq!(view, before);
        assert_eq!(view.revision(), Revision(5));
    }

    #[test]
    fn leaving_clears_a_disconnected_member() {
        let mut view = RoomView::new(parts()).unwrap();
        let drop = RoomUpdate::MemberDisconnected {
            member: MemberId(1),
            revision: Revision(6),
        };
        assert_eq!(view.apply(drop), Ok(Applied::Applied));
        assert_eq!(view.disconnected(), &[MemberId(1)]);
        let left = RoomUpdate::MemberLeft {
            member: MemberId(1),
            host: MemberId(2),
            revision: Revision(7),
        };
        assert_eq!(view.apply(left), Ok(Applied::Applied));
        assert_eq!(view.disconnected(), &[]);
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
