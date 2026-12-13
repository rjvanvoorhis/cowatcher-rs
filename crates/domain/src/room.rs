//! A room: members, media, chat, and the active item's playback state.

use crate::chat::{CHAT_HISTORY_CAPACITY, ChatHistory, ChatMessage, ChatText};
use crate::ids::{MemberId, RoomCode};
use crate::media::{MediaFingerprint, MediaItem};
use crate::member::Member;
use crate::playback::{PlaybackError, PlaybackIntent, PlaybackState};
use crate::time::{Millis, ServerInstant};
use std::collections::HashSet;
use std::fmt;
use thiserror::Error;

/// The most members a room admits.
pub const MAX_MEMBERS: usize = 16;
/// The most media items a room holds.
pub const MAX_MEDIA_ITEMS: usize = 100;

/// Counts changes to a room's membership, media, and playback; chat has its
/// own sequence numbers and does not bump it.
///
/// # Examples
///
/// ```
/// use domain::room::Revision;
///
/// assert_eq!(Revision(4).to_string(), "4");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Revision(pub u64);

impl fmt::Display for Revision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// The room's selected media item and its playback state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveMedia {
    fingerprint: MediaFingerprint,
    playback: PlaybackState,
}

impl ActiveMedia {
    /// An active item as a client learns it from the server. `Room` never
    /// accepts one from outside, so its own invariant is unaffected.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::media::MediaFingerprint;
    /// use domain::playback::PlaybackState;
    /// use domain::room::ActiveMedia;
    /// use domain::time::Millis;
    ///
    /// let playback = PlaybackState::paused(Millis(0), Millis(90_000))?;
    /// let active = ActiveMedia::new(MediaFingerprint::parse("abc")?, playback);
    /// assert_eq!(active.fingerprint().as_str(), "abc");
    /// assert_eq!(active.playback(), &playback);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn new(fingerprint: MediaFingerprint, playback: PlaybackState) -> Self {
        ActiveMedia {
            fingerprint,
            playback,
        }
    }

    /// Which item (by fingerprint) is active.
    #[must_use]
    pub fn fingerprint(&self) -> &MediaFingerprint {
        &self.fingerprint
    }

    /// The item's playback state; its duration is the item's duration.
    #[must_use]
    pub fn playback(&self) -> &PlaybackState {
        &self.playback
    }
}

/// What happened when a member was removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Departure {
    /// A non-host member left.
    Left,
    /// The host left; `to` is now host.
    HostPassed { to: MemberId },
    /// The only member asked to leave. The room is NOT changed; the caller
    /// closes the room.
    LastMember,
}

/// Why a room operation was refused. The room is left unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RoomError {
    #[error("member {0} is not in the room")]
    NotAMember(MemberId),
    #[error("member {0} is not the host")]
    NotHost(MemberId),
    #[error("member {0} is already in the room")]
    AlreadyMember(MemberId),
    #[error("the room is full ({max} members)")]
    RoomFull { max: usize },
    #[error("media {0} is already in the room")]
    DuplicateMedia(MediaFingerprint),
    #[error("a room holds at most {max} media items")]
    TooManyMedia { max: usize },
    #[error("media {0} is not in the room")]
    UnknownMedia(MediaFingerprint),
    #[error("no media is active")]
    NoActiveMedia,
    #[error(transparent)]
    Playback(#[from] PlaybackError),
}

/// A watch-together room.
///
/// Invariants: there is always at least one member; the host is a member;
/// media fingerprints are unique; the active item is one of the media.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    code: RoomCode,
    host: MemberId,
    members: Vec<Member>,
    media: Vec<MediaItem>,
    active: Option<ActiveMedia>,
    chat: ChatHistory,
    revision: Revision,
}

impl Room {
    /// Creates a room with `host` as its only member and host.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::{Revision, Room};
    ///
    /// let host = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let room = Room::create(RoomCode::parse("K7Q2XM")?, host, vec![])?;
    /// assert_eq!(room.host(), MemberId(1));
    /// assert_eq!(room.members().len(), 1);
    /// assert_eq!(room.revision(), Revision(0));
    /// assert!(room.active().is_none());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RoomError::TooManyMedia`] if more than [`MAX_MEDIA_ITEMS`], then
    /// [`RoomError::DuplicateMedia`] for the first repeated fingerprint:
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::{Room, RoomError};
    /// use domain::time::Millis;
    ///
    /// let host = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let code = RoomCode::parse("K7Q2XM")?;
    /// let item = MediaItem::new(MediaFingerprint::parse("a")?, MediaTitle::parse("A")?, Millis(1))?;
    ///
    /// let dup = Room::create(code.clone(), host.clone(), vec![item.clone(), item.clone()]);
    /// assert_eq!(dup, Err(RoomError::DuplicateMedia(item.fingerprint().clone())));
    ///
    /// let many = vec![item; 101];
    /// assert_eq!(Room::create(code, host, many), Err(RoomError::TooManyMedia { max: 100 }));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn create(code: RoomCode, host: Member, media: Vec<MediaItem>) -> Result<Room, RoomError> {
        if media.len() > MAX_MEDIA_ITEMS {
            return Err(RoomError::TooManyMedia {
                max: MAX_MEDIA_ITEMS,
            });
        }
        let mut seen = HashSet::new();
        for item in &media {
            if !seen.insert(item.fingerprint()) {
                return Err(RoomError::DuplicateMedia(item.fingerprint().clone()));
            }
        }
        Ok(Room {
            code,
            host: host.id,
            members: vec![host],
            media,
            active: None,
            chat: ChatHistory::new(CHAT_HISTORY_CAPACITY),
            revision: Revision(0),
        })
    }

    fn bump(&mut self) {
        self.revision = Revision(self.revision.0.saturating_add(1));
    }

    fn require_host(&self, by: MemberId) -> Result<(), RoomError> {
        if !self.is_member(by) {
            return Err(RoomError::NotAMember(by));
        }
        if by != self.host {
            return Err(RoomError::NotHost(by));
        }
        Ok(())
    }

    /// Adds a member at the end of the join order.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::{Revision, Room};
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let bo = Member { id: MemberId(2), name: DisplayName::parse("Bo")? };
    /// let mut room = Room::create(RoomCode::parse("K7Q2XM")?, ana, vec![])?;
    /// room.admit(bo)?;
    /// assert_eq!(room.members().len(), 2);
    /// assert_eq!(room.revision(), Revision(1));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RoomError::AlreadyMember`], then [`RoomError::RoomFull`]; the room is
    /// unchanged:
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::{Revision, Room, RoomError};
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let mut room = Room::create(RoomCode::parse("K7Q2XM")?, ana.clone(), vec![])?;
    /// assert_eq!(room.admit(ana), Err(RoomError::AlreadyMember(MemberId(1))));
    /// assert_eq!(room.revision(), Revision(0));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn admit(&mut self, member: Member) -> Result<(), RoomError> {
        if self.is_member(member.id) {
            return Err(RoomError::AlreadyMember(member.id));
        }
        if self.members.len() >= MAX_MEMBERS {
            return Err(RoomError::RoomFull { max: MAX_MEMBERS });
        }
        self.members.push(member);
        self.bump();
        Ok(())
    }

    /// Removes a member. If the host goes, the longest-present remaining
    /// member becomes host. The only member cannot be removed: the room is
    /// left as is and [`Departure::LastMember`] tells the caller to close it.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::{Departure, Room};
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let bo = Member { id: MemberId(2), name: DisplayName::parse("Bo")? };
    /// let mut room = Room::create(RoomCode::parse("K7Q2XM")?, ana, vec![])?;
    /// room.admit(bo)?;
    /// assert_eq!(room.remove_member(MemberId(1))?, Departure::HostPassed { to: MemberId(2) });
    /// assert_eq!(room.host(), MemberId(2));
    /// assert_eq!(room.remove_member(MemberId(2))?, Departure::LastMember);
    /// assert!(room.is_member(MemberId(2)));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RoomError::NotAMember`]; the room is unchanged:
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::{Revision, Room, RoomError};
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let mut room = Room::create(RoomCode::parse("K7Q2XM")?, ana, vec![])?;
    /// assert_eq!(room.remove_member(MemberId(9)), Err(RoomError::NotAMember(MemberId(9))));
    /// assert_eq!(room.revision(), Revision(0));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn remove_member(&mut self, id: MemberId) -> Result<Departure, RoomError> {
        let index = self
            .members
            .iter()
            .position(|m| m.id == id)
            .ok_or(RoomError::NotAMember(id))?;
        if self.members.len() == 1 {
            return Ok(Departure::LastMember);
        }
        self.members.remove(index);
        self.bump();
        if id == self.host {
            // Cannot panic: there were at least two members, one was removed.
            let to = self.members[0].id;
            self.host = to;
            Ok(Departure::HostPassed { to })
        } else {
            Ok(Departure::Left)
        }
    }

    /// Adds a media item to the room. Host only.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::{Revision, Room};
    /// use domain::time::Millis;
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let mut room = Room::create(RoomCode::parse("K7Q2XM")?, ana, vec![])?;
    /// let item = MediaItem::new(MediaFingerprint::parse("a")?, MediaTitle::parse("A")?, Millis(10))?;
    /// room.add_media(MemberId(1), item)?;
    /// assert_eq!(room.media().len(), 1);
    /// assert_eq!(room.revision(), Revision(1));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RoomError::NotAMember`], [`RoomError::NotHost`],
    /// [`RoomError::DuplicateMedia`], [`RoomError::TooManyMedia`], in that
    /// order; the room is unchanged:
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::{Revision, Room, RoomError};
    /// use domain::time::Millis;
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let bo = Member { id: MemberId(2), name: DisplayName::parse("Bo")? };
    /// let mut room = Room::create(RoomCode::parse("K7Q2XM")?, ana, vec![])?;
    /// room.admit(bo)?;
    /// let item = MediaItem::new(MediaFingerprint::parse("a")?, MediaTitle::parse("A")?, Millis(10))?;
    /// let before = room.clone();
    ///
    /// assert_eq!(room.add_media(MemberId(9), item.clone()), Err(RoomError::NotAMember(MemberId(9))));
    /// assert_eq!(room.add_media(MemberId(2), item.clone()), Err(RoomError::NotHost(MemberId(2))));
    /// assert_eq!(room, before);
    ///
    /// room.add_media(MemberId(1), item.clone())?;
    /// let revision = room.revision();
    /// assert_eq!(
    ///     room.add_media(MemberId(1), item.clone()),
    ///     Err(RoomError::DuplicateMedia(item.fingerprint().clone())),
    /// );
    /// assert_eq!(room.revision(), revision);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn add_media(&mut self, by: MemberId, item: MediaItem) -> Result<(), RoomError> {
        self.require_host(by)?;
        if self
            .media
            .iter()
            .any(|m| m.fingerprint() == item.fingerprint())
        {
            return Err(RoomError::DuplicateMedia(item.fingerprint().clone()));
        }
        if self.media.len() >= MAX_MEDIA_ITEMS {
            return Err(RoomError::TooManyMedia {
                max: MAX_MEDIA_ITEMS,
            });
        }
        self.media.push(item);
        self.bump();
        Ok(())
    }

    /// Picks the active media item (paused at the start), or clears it with
    /// `None`. Host only. Selecting what is already active changes nothing.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::playback::Phase;
    /// use domain::room::{Revision, Room};
    /// use domain::time::Millis;
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let fp = MediaFingerprint::parse("a")?;
    /// let item = MediaItem::new(fp.clone(), MediaTitle::parse("A")?, Millis(10))?;
    /// let mut room = Room::create(RoomCode::parse("K7Q2XM")?, ana, vec![item])?;
    ///
    /// room.select_media(MemberId(1), Some(&fp))?;
    /// let active = room.active().expect("selected");
    /// assert_eq!(active.playback().phase(), Phase::Paused { at: Millis(0) });
    /// assert_eq!(room.revision(), Revision(1));
    ///
    /// room.select_media(MemberId(1), Some(&fp))?; // already active: no change
    /// assert_eq!(room.revision(), Revision(1));
    ///
    /// room.select_media(MemberId(1), None)?;
    /// assert!(room.active().is_none());
    /// assert_eq!(room.revision(), Revision(2));
    /// room.select_media(MemberId(1), None)?; // already none: no change
    /// assert_eq!(room.revision(), Revision(2));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RoomError::NotAMember`], [`RoomError::NotHost`],
    /// [`RoomError::UnknownMedia`]; the room is unchanged:
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::MediaFingerprint;
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::{Revision, Room, RoomError};
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let bo = Member { id: MemberId(2), name: DisplayName::parse("Bo")? };
    /// let mut room = Room::create(RoomCode::parse("K7Q2XM")?, ana, vec![])?;
    /// room.admit(bo)?;
    /// let fp = MediaFingerprint::parse("nope")?;
    /// assert_eq!(room.select_media(MemberId(9), None), Err(RoomError::NotAMember(MemberId(9))));
    /// assert_eq!(room.select_media(MemberId(2), None), Err(RoomError::NotHost(MemberId(2))));
    /// assert_eq!(
    ///     room.select_media(MemberId(1), Some(&fp)),
    ///     Err(RoomError::UnknownMedia(fp.clone())),
    /// );
    /// assert_eq!(room.revision(), Revision(1));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn select_media(
        &mut self,
        by: MemberId,
        fingerprint: Option<&MediaFingerprint>,
    ) -> Result<(), RoomError> {
        self.require_host(by)?;
        match fingerprint {
            None => {
                if self.active.take().is_some() {
                    self.bump();
                }
            }
            Some(fp) => {
                if self.active.as_ref().is_some_and(|a| a.fingerprint() == fp) {
                    return Ok(());
                }
                let item = self
                    .media
                    .iter()
                    .find(|m| m.fingerprint() == fp)
                    .ok_or_else(|| RoomError::UnknownMedia(fp.clone()))?;
                let playback = PlaybackState::paused(Millis(0), item.duration())?;
                self.active = Some(ActiveMedia {
                    fingerprint: fp.clone(),
                    playback,
                });
                self.bump();
            }
        }
        Ok(())
    }

    /// Applies a member's playback intent to the active item at server time
    /// `now`. Any member may do this. The revision goes up only if the
    /// playback state actually changed; a repeated intent is accepted and
    /// changes nothing.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::playback::{Phase, PlaybackIntent};
    /// use domain::room::{Revision, Room};
    /// use domain::time::{Millis, ServerInstant};
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let fp = MediaFingerprint::parse("a")?;
    /// let item = MediaItem::new(fp.clone(), MediaTitle::parse("T")?, Millis(90_000))?;
    /// let mut room = Room::create(RoomCode::parse("K7Q2XM")?, ana, vec![item])?;
    /// room.select_media(MemberId(1), Some(&fp))?;
    /// assert_eq!(room.revision(), Revision(1));
    ///
    /// room.apply(MemberId(1), PlaybackIntent::Play, ServerInstant(1_000))?;
    /// let active = room.active().expect("selected");
    /// assert_eq!(
    ///     active.playback().phase(),
    ///     Phase::Playing { from: Millis(0), since: ServerInstant(1_000) },
    /// );
    /// assert_eq!(room.revision(), Revision(2));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RoomError::NotAMember`], then [`RoomError::NoActiveMedia`], then
    /// [`RoomError::Playback`] (`AtEnd`, `PastEnd`); the room is unchanged:
    ///
    /// ```
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::playback::{PlaybackError, PlaybackIntent};
    /// use domain::room::{Room, RoomError};
    /// use domain::time::{Millis, ServerInstant};
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let fp = MediaFingerprint::parse("a")?;
    /// let item = MediaItem::new(fp.clone(), MediaTitle::parse("T")?, Millis(90_000))?;
    /// let mut room = Room::create(RoomCode::parse("K7Q2XM")?, ana, vec![item])?;
    /// let now = ServerInstant(1_000);
    ///
    /// let before = room.clone();
    /// assert_eq!(
    ///     room.apply(MemberId(9), PlaybackIntent::Play, now),
    ///     Err(RoomError::NotAMember(MemberId(9))),
    /// );
    /// assert_eq!(
    ///     room.apply(MemberId(1), PlaybackIntent::Play, now),
    ///     Err(RoomError::NoActiveMedia),
    /// );
    /// assert_eq!(room, before);
    ///
    /// room.select_media(MemberId(1), Some(&fp))?;
    /// let before = room.clone();
    /// assert!(matches!(
    ///     room.apply(MemberId(1), PlaybackIntent::Seek(Millis(90_001)), now),
    ///     Err(RoomError::Playback(PlaybackError::PastEnd { .. })),
    /// ));
    /// assert_eq!(room.revision(), before.revision());
    /// assert_eq!(room.active(), before.active());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn apply(
        &mut self,
        by: MemberId,
        intent: PlaybackIntent,
        now: ServerInstant,
    ) -> Result<(), RoomError> {
        if !self.is_member(by) {
            return Err(RoomError::NotAMember(by));
        }
        let Some(active) = self.active.as_mut() else {
            return Err(RoomError::NoActiveMedia);
        };
        let mut next = active.playback;
        match intent {
            PlaybackIntent::Play => next.play(now)?,
            PlaybackIntent::Pause => next.pause(now),
            PlaybackIntent::Seek(to) => next.seek(to, now)?,
        }
        if next == active.playback {
            return Ok(());
        }
        active.playback = next;
        self.bump();
        Ok(())
    }

    /// Records a chat message from a member. Does not bump the revision.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::chat::{ChatSeq, ChatText};
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::{Revision, Room};
    /// use domain::time::ServerInstant;
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let mut room = Room::create(RoomCode::parse("K7Q2XM")?, ana, vec![])?;
    /// let message = room.post_chat(MemberId(1), ChatText::parse("hi")?, ServerInstant(5))?;
    /// assert_eq!(message.seq, ChatSeq(1));
    /// assert_eq!(room.chat().len(), 1);
    /// assert_eq!(room.revision(), Revision(0));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RoomError::NotAMember`]; the room is unchanged:
    ///
    /// ```
    /// use domain::chat::ChatText;
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::{Room, RoomError};
    /// use domain::time::ServerInstant;
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let mut room = Room::create(RoomCode::parse("K7Q2XM")?, ana, vec![])?;
    /// let result = room.post_chat(MemberId(9), ChatText::parse("hi")?, ServerInstant(5));
    /// assert_eq!(result, Err(RoomError::NotAMember(MemberId(9))));
    /// assert!(room.chat().is_empty());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn post_chat(
        &mut self,
        by: MemberId,
        text: ChatText,
        at: ServerInstant,
    ) -> Result<ChatMessage, RoomError> {
        let member = self
            .members
            .iter()
            .find(|m| m.id == by)
            .ok_or(RoomError::NotAMember(by))?;
        Ok(self.chat.push(member, text, at))
    }

    /// The room's join code.
    #[must_use]
    pub fn code(&self) -> &RoomCode {
        &self.code
    }

    /// The current host.
    #[must_use]
    pub fn host(&self) -> MemberId {
        self.host
    }

    /// Members in join order; never empty.
    #[must_use]
    pub fn members(&self) -> &[Member] {
        &self.members
    }

    /// The member with this id, if present.
    #[must_use]
    pub fn member(&self, id: MemberId) -> Option<&Member> {
        self.members.iter().find(|m| m.id == id)
    }

    /// Whether `id` is in the room.
    #[must_use]
    pub fn is_member(&self, id: MemberId) -> bool {
        self.member(id).is_some()
    }

    /// Available media, in the order added.
    #[must_use]
    pub fn media(&self) -> &[MediaItem] {
        &self.media
    }

    /// The active media item, if one is selected.
    #[must_use]
    pub fn active(&self) -> Option<&ActiveMedia> {
        self.active.as_ref()
    }

    /// The chat history.
    #[must_use]
    pub fn chat(&self) -> &ChatHistory {
        &self.chat
    }

    /// The current revision.
    #[must_use]
    pub fn revision(&self) -> Revision {
        self.revision
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::MediaTitle;
    use crate::member::DisplayName;

    fn member(id: u64, name: &str) -> Member {
        Member {
            id: MemberId(id),
            name: DisplayName::parse(name).unwrap(),
        }
    }

    fn item(fp: &str) -> MediaItem {
        MediaItem::new(
            MediaFingerprint::parse(fp).unwrap(),
            MediaTitle::parse("T").unwrap(),
            Millis(1000),
        )
        .unwrap()
    }

    fn code() -> RoomCode {
        RoomCode::parse("K7Q2XM").unwrap()
    }

    fn room() -> Room {
        Room::create(code(), member(1, "Ana"), vec![item("a")]).unwrap()
    }

    #[test]
    fn apply_noops_leave_revision() {
        let fp = MediaFingerprint::parse("a").unwrap();
        let ana = MemberId(1);
        let t = |ms| ServerInstant(ms);
        // (name, setup intents applied at t(100), intent, now, revision should change)
        let cases: Vec<(
            &str,
            Vec<PlaybackIntent>,
            PlaybackIntent,
            ServerInstant,
            bool,
        )> = vec![
            (
                "pause while paused",
                vec![],
                PlaybackIntent::Pause,
                t(200),
                false,
            ),
            (
                "play while playing",
                vec![PlaybackIntent::Play],
                PlaybackIntent::Play,
                t(200),
                false,
            ),
            (
                "seek to current paused position",
                vec![],
                PlaybackIntent::Seek(Millis(0)),
                t(200),
                false,
            ),
            (
                "seek to same position while playing moves the anchor",
                vec![PlaybackIntent::Play],
                PlaybackIntent::Seek(Millis(0)),
                t(200),
                true,
            ),
        ];
        for (name, setup, intent, now, changes) in cases {
            let mut room = room();
            room.select_media(ana, Some(&fp)).unwrap();
            for s in setup {
                room.apply(ana, s, t(100)).unwrap();
            }
            let before = room.revision();
            room.apply(ana, intent, now).unwrap();
            let expected = if changes {
                Revision(before.0 + 1)
            } else {
                before
            };
            assert_eq!(room.revision(), expected, "{name}");
        }
    }

    #[test]
    fn media_boundary() {
        let hundred: Vec<_> = (0..100).map(|i| item(&format!("f{i}"))).collect();
        assert!(Room::create(code(), member(1, "Ana"), hundred).is_ok());
        let over: Vec<_> = (0..101).map(|i| item(&format!("f{i}"))).collect();
        assert_eq!(
            Room::create(code(), member(1, "Ana"), over),
            Err(RoomError::TooManyMedia { max: 100 })
        );
    }

    #[test]
    fn add_media_limit() {
        let mut room = Room::create(code(), member(1, "Ana"), vec![]).unwrap();
        for i in 0..100 {
            room.add_media(MemberId(1), item(&format!("f{i}"))).unwrap();
        }
        let before = room.clone();
        assert_eq!(
            room.add_media(MemberId(1), item("extra")),
            Err(RoomError::TooManyMedia { max: 100 })
        );
        assert_eq!(room, before);
    }

    #[test]
    fn member_boundary() {
        let mut room = room();
        for id in 2..=16 {
            room.admit(member(id, "M")).unwrap();
        }
        assert_eq!(room.members().len(), 16);
        let before = room.clone();
        assert_eq!(
            room.admit(member(17, "M")),
            Err(RoomError::RoomFull { max: 16 })
        );
        assert_eq!(room, before);
    }

    #[test]
    fn host_handover() {
        let mut room = room();
        room.admit(member(2, "B")).unwrap();
        room.admit(member(3, "C")).unwrap();
        assert_eq!(
            room.remove_member(MemberId(1)),
            Ok(Departure::HostPassed { to: MemberId(2) })
        );
        assert_eq!(room.host(), MemberId(2));
        assert_eq!(room.remove_member(MemberId(3)), Ok(Departure::Left));
        assert_eq!(room.remove_member(MemberId(2)), Ok(Departure::LastMember));
        assert!(room.is_member(MemberId(2)));
    }

    #[test]
    fn revision_table() {
        let fp = MediaFingerprint::parse("a").unwrap();
        let mut room = room();
        let expect = |room: &Room, want: u64, what: &str| {
            assert_eq!(room.revision(), Revision(want), "{what}");
        };
        expect(&room, 0, "create");
        room.admit(member(2, "B")).unwrap();
        expect(&room, 1, "admit");
        assert!(room.admit(member(2, "B")).is_err());
        expect(&room, 1, "admit error");
        room.add_media(MemberId(1), item("b")).unwrap();
        expect(&room, 2, "add_media");
        assert!(room.add_media(MemberId(2), item("c")).is_err());
        expect(&room, 2, "add_media error");
        room.select_media(MemberId(1), Some(&fp)).unwrap();
        expect(&room, 3, "select changes");
        room.select_media(MemberId(1), Some(&fp)).unwrap();
        expect(&room, 3, "select same");
        assert!(room.select_media(MemberId(2), None).is_err());
        expect(&room, 3, "select error");
        room.select_media(MemberId(1), None).unwrap();
        expect(&room, 4, "clear");
        room.select_media(MemberId(1), None).unwrap();
        expect(&room, 4, "clear again");
        room.post_chat(
            MemberId(2),
            ChatText::parse("hi").unwrap(),
            ServerInstant(1),
        )
        .unwrap();
        expect(&room, 4, "chat");
        assert!(
            room.post_chat(
                MemberId(9),
                ChatText::parse("hi").unwrap(),
                ServerInstant(1)
            )
            .is_err()
        );
        expect(&room, 4, "chat error");
        assert_eq!(room.remove_member(MemberId(2)), Ok(Departure::Left));
        expect(&room, 5, "remove");
        assert!(room.remove_member(MemberId(9)).is_err());
        expect(&room, 5, "remove error");
        assert_eq!(room.remove_member(MemberId(1)), Ok(Departure::LastMember));
        expect(&room, 5, "last member");
    }

    #[test]
    fn selecting_active_item_keeps_playback() {
        let fp = MediaFingerprint::parse("a").unwrap();
        let mut room = room();
        room.select_media(MemberId(1), Some(&fp)).unwrap();
        let before = room.clone();
        room.select_media(MemberId(1), Some(&fp)).unwrap();
        assert_eq!(room, before);
    }
}
