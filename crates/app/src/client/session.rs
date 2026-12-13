//! The client's session in one joined room: applies room updates, forwards
//! genuine player actions as intents, corrects drift, and estimates the
//! server's clock offset. All of it shares one mutable state, so it is one
//! struct driven by one input enum rather than one struct per use case.

use super::ports::{
    FingerprintError, GatewayError, LocalClock, MediaFingerprinter, MediaPlayer, PlayerError,
    RejectReason, Rejection, ServerEvent, SessionGateway,
};
use domain::chat::{ChatMessage, ChatText};
use domain::clock::{ClockOffset, TimeSample};
use domain::drift::{Correction, correction};
use domain::echo::{EchoFilter, Origin, PlayerCommand, PlayerEvent};
use domain::ids::RoomCode;
use domain::markup;
use domain::media::{MediaError, MediaFingerprint, MediaItem, MediaTitle};
use domain::member::{DisplayName, Member};
use domain::pending::PendingRequests;
use domain::playback::{Phase, PlaybackIntent};
use domain::time::{LocalInstant, Millis, ServerInstant};
use domain::view::{Applied, RoomUpdate, RoomView, ViewError};
use std::path::PathBuf;

/// Pings sent when a session starts, so an offset is known within one round trip.
pub const INITIAL_PINGS: usize = 5;
/// Local time between later pings (clocks drift; samples go stale).
pub const PING_INTERVAL: Millis = Millis(10_000);
/// Clock samples kept; the oldest is dropped beyond this.
pub const MAX_SAMPLES: usize = 16;
/// How long a chat message stays on the video: long enough to read a sentence.
pub const CHAT_OVERLAY: Millis = Millis(6_000);
/// The most characters of one message drawn over the video; longer ones end with "…".
pub const CHAT_OVERLAY_MAX_CHARS: usize = 200;

/// The on-screen form of a chat message: `Name: text`, with the text stripped
/// of markup (`domain::markup::plain`) and cut to [`CHAT_OVERLAY_MAX_CHARS`]
/// characters (not bytes), and `…` when it was cut.
fn overlay_text(message: &ChatMessage) -> String {
    let text = markup::plain(message.text.as_str());
    let mut out = format!("{}: ", message.author_name.as_str());
    out.extend(text.chars().take(CHAT_OVERLAY_MAX_CHARS));
    if text.chars().count() > CHAT_OVERLAY_MAX_CHARS {
        out.push('…');
    }
    out
}

/// Everything that drives a session, merged into one stream by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientInput {
    /// Something the server sent.
    Server(ServerEvent),
    /// The player reported something.
    Player(PlayerEvent),
    /// The player process ended.
    PlayerExited,
    /// The user asked for this from the UI (not through the player).
    Request(PlaybackIntent),
    /// The user (the host) picked the active item from the UI.
    SelectMedia(Option<MediaFingerprint>),
    /// The user typed a chat message.
    Chat(ChatText),
    /// The host shares this file: added to the room if new, then made active.
    Share { file: PathBuf, title: MediaTitle },
    /// The user's own copy of what the room plays (or will play).
    PickCopy(PathBuf),
    /// Reopen the player the user closed.
    OpenPlayer,
    /// The caller's periodic timer (about once a second; the session doesn't care exactly).
    Tick,
}

/// Something the user should be told about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// The server refused one of this client's requests.
    Rejected(Rejection),
    /// The room switched to an item that isn't the local file; the player is held paused.
    MediaMismatch { active: MediaFingerprint },
    /// A chat message arrived (this client's own come back this way too).
    Chat(ChatMessage),
    /// The connection dropped; the player is paused and the gateway is reconnecting.
    ConnectionLost,
    /// The connection is back and the view was rebuilt from a fresh snapshot.
    Rejoined,
    /// The input needed the server but the session is offline; nothing was sent.
    NotConnected,
    /// Another member lost their connection (they keep their seat for a while).
    MemberDropped { member: Member },
    /// Another member's connection is back.
    MemberBack { member: Member },
    /// The user closed the player (the room was paused if it was playing).
    PlayerClosed,
    /// The chosen file can't be watched; the session goes on.
    CannotWatch(WatchError),
}

/// Why a chosen file can't be watched.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WatchError {
    #[error(transparent)]
    Fingerprint(#[from] FingerprintError),
    #[error(transparent)]
    Player(#[from] PlayerError),
    #[error(transparent)]
    Media(#[from] MediaError),
}

/// Why a session failed or ended.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Gateway(#[from] GatewayError),
    #[error(transparent)]
    Player(#[from] PlayerError),
    #[error(transparent)]
    Fingerprint(#[from] FingerprintError),
    #[error(transparent)]
    Media(#[from] MediaError),
    #[error(transparent)]
    View(#[from] ViewError),
}

/// What a loaded-or-loadable local file is: where it is and what it fingerprints as.
#[derive(Debug, Clone)]
struct LocalCopy {
    path: PathBuf,
    fingerprint: MediaFingerprint,
}

/// One client's session in one room.
///
/// The player is optional: a session starts without one and asks for one
/// through [`ClientSession::wants_player`]; the caller opens it and hands it
/// over with [`ClientSession::attach_player`].
pub struct ClientSession<G, P, C, F> {
    gateway: G,
    clock: C,
    fingerprinter: F,
    player: Option<P>,
    /// The file the user shared or picked.
    copy: Option<LocalCopy>,
    /// What the open player has loaded (`None` without a player).
    loaded: Option<MediaFingerprint>,
    /// A shared file not yet in the room's list: added with the player's duration once loaded.
    pending_share: Option<MediaTitle>,
    /// The user closed the player; not reopened until `OpenPlayer`, a new
    /// share or pick, or a new active item.
    dismissed: bool,
    view: RoomView,
    echo: EchoFilter,
    pending: PendingRequests,
    samples: Vec<TimeSample>,
    offset: Option<ClockOffset>,
    last_ping: LocalInstant,
    /// False between `ConnectionLost` and `Rejoined`.
    online: bool,
}

impl<G, P, C, F> ClientSession<G, P, C, F>
where
    G: SessionGateway + Sync,
    P: MediaPlayer + Sync,
    C: LocalClock + Sync,
    F: MediaFingerprinter + Sync,
{
    /// Creates a room and starts the clock pings. There is no player and no
    /// file yet: the host shares one later with [`ClientInput::Share`].
    ///
    /// `P` is not inferable from the arguments; name it, as the examples do.
    ///
    /// # Examples
    ///
    /// ```
    /// use app::client::session::{ClientSession, INITIAL_PINGS};
    /// use app::testing::{FakeGateway, FakePlayer, FixedFingerprinter, GatewayCall, ManualLocalClock};
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::MediaFingerprint;
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::Revision;
    /// use domain::time::LocalInstant;
    /// use domain::view::RoomViewParts;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let gateway = Arc::new(FakeGateway::new(Ok(RoomViewParts {
    ///     disconnected: vec![],
    ///     code: RoomCode::parse("K7Q2XM")?,
    ///     me: MemberId(1),
    ///     host: MemberId(1),
    ///     revision: Revision(0),
    ///     members: vec![ana.clone()],
    ///     media: vec![],
    ///     active: None,
    ///     chat: vec![],
    /// })));
    /// let session = ClientSession::<_, Arc<FakePlayer>, _, _>::create(
    ///     gateway.clone(),
    ///     ManualLocalClock::new(LocalInstant(1_000)),
    ///     FixedFingerprinter::new(MediaFingerprint::parse("film")?),
    ///     ana.name.clone(),
    /// )
    /// .await?;
    /// let mut expected = vec![GatewayCall::CreateRoom { name: ana.name }];
    /// expected.extend(vec![GatewayCall::Ping(LocalInstant(1_000)); INITIAL_PINGS]);
    /// assert_eq!(gateway.calls(), expected);
    /// assert!(session.view().is_host());
    /// assert!(!session.wants_player());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`SessionError::Gateway`] if the server refuses or the connection is
    /// down, and [`SessionError::View`] if the snapshot is invalid.
    ///
    /// ```
    /// use app::client::ports::GatewayError;
    /// use app::client::session::{ClientSession, SessionError};
    /// use app::testing::{FakeGateway, FakePlayer, FixedFingerprinter, ManualLocalClock};
    /// use domain::media::MediaFingerprint;
    /// use domain::member::DisplayName;
    /// use domain::time::LocalInstant;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let result = ClientSession::<_, Arc<FakePlayer>, _, _>::create(
    ///     Arc::new(FakeGateway::new(Err(GatewayError::Disconnected))),
    ///     ManualLocalClock::new(LocalInstant(1_000)),
    ///     FixedFingerprinter::new(MediaFingerprint::parse("film")?),
    ///     DisplayName::parse("Ana")?,
    /// )
    /// .await;
    /// assert!(matches!(result, Err(SessionError::Gateway(GatewayError::Disconnected))));
    /// # Ok(())
    /// # }
    /// ```
    pub async fn create(
        gateway: G,
        clock: C,
        fingerprinter: F,
        name: DisplayName,
    ) -> Result<Self, SessionError> {
        let parts = gateway.create_room(name).await?;
        let view = RoomView::new(parts)?;
        let last_ping = clock.now();
        let mut session = Self::build(gateway, clock, fingerprinter, view, last_ping);
        session.ping_burst().await?;
        Ok(session)
    }

    /// Joins a room and starts the clock pings. There is no player and no
    /// file yet: the user picks their copy later with
    /// [`ClientInput::PickCopy`].
    ///
    /// # Examples
    ///
    /// ```
    /// use app::client::session::{ClientSession, INITIAL_PINGS};
    /// use app::testing::{FakeGateway, FakePlayer, FixedFingerprinter, GatewayCall, ManualLocalClock};
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::playback::PlaybackState;
    /// use domain::room::{ActiveMedia, Revision};
    /// use domain::time::{LocalInstant, Millis};
    /// use domain::view::RoomViewParts;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let film = MediaFingerprint::parse("film")?;
    /// let item = MediaItem::new(film.clone(), MediaTitle::parse("Film")?, Millis(5_400_000))?;
    /// let code = RoomCode::parse("K7Q2XM")?;
    /// let bo = DisplayName::parse("Bo")?;
    /// let gateway = Arc::new(FakeGateway::new(Ok(RoomViewParts {
    ///     disconnected: vec![],
    ///     code: code.clone(),
    ///     me: MemberId(2),
    ///     host: MemberId(1),
    ///     revision: Revision(4),
    ///     members: vec![
    ///         Member { id: MemberId(1), name: DisplayName::parse("Ana")? },
    ///         Member { id: MemberId(2), name: bo.clone() },
    ///     ],
    ///     media: vec![item],
    ///     active: Some(ActiveMedia::new(film.clone(), PlaybackState::paused(Millis(0), Millis(5_400_000))?)),
    ///     chat: vec![],
    /// })));
    /// let session = ClientSession::<_, Arc<FakePlayer>, _, _>::join(
    ///     gateway.clone(),
    ///     ManualLocalClock::new(LocalInstant(1_000)),
    ///     FixedFingerprinter::new(film),
    ///     code.clone(),
    ///     bo.clone(),
    /// )
    /// .await?;
    /// let mut expected = vec![GatewayCall::JoinRoom { code, name: bo }];
    /// expected.extend(vec![GatewayCall::Ping(LocalInstant(1_000)); INITIAL_PINGS]);
    /// assert_eq!(gateway.calls(), expected);
    /// assert_eq!(session.offset(), None);
    /// assert!(!session.active_is_local());
    /// assert!(!session.wants_player());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`SessionError::Gateway`] if the server refuses, and
    /// [`SessionError::View`] if the snapshot is invalid.
    ///
    /// ```
    /// use app::client::ports::{GatewayError, RejectReason, Rejection};
    /// use app::client::session::{ClientSession, SessionError};
    /// use app::testing::{FakeGateway, FakePlayer, FixedFingerprinter, ManualLocalClock};
    /// use domain::ids::RoomCode;
    /// use domain::media::MediaFingerprint;
    /// use domain::member::DisplayName;
    /// use domain::time::LocalInstant;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let refusal = Rejection { reason: RejectReason::RoomNotFound, message: "no such room".into() };
    /// let result = ClientSession::<_, Arc<FakePlayer>, _, _>::join(
    ///     Arc::new(FakeGateway::new(Err(GatewayError::Rejected(refusal)))),
    ///     ManualLocalClock::new(LocalInstant(1_000)),
    ///     FixedFingerprinter::new(MediaFingerprint::parse("film")?),
    ///     RoomCode::parse("K7Q2XM")?,
    ///     DisplayName::parse("Bo")?,
    /// )
    /// .await;
    /// assert!(matches!(result, Err(SessionError::Gateway(GatewayError::Rejected(_)))));
    /// # Ok(())
    /// # }
    /// ```
    pub async fn join(
        gateway: G,
        clock: C,
        fingerprinter: F,
        code: RoomCode,
        name: DisplayName,
    ) -> Result<Self, SessionError> {
        let parts = gateway.join_room(code, name).await?;
        let view = RoomView::new(parts)?;
        let last_ping = clock.now();
        let mut session = Self::build(gateway, clock, fingerprinter, view, last_ping);
        session.ping_burst().await?;
        Ok(session)
    }

    /// Hands the session a freshly opened player and loads the user's copy
    /// into it. If the copy was a pending share, its item is added to the
    /// room (with the player's duration) and selected. A player closed by the
    /// user (`PlayerError::Exited`) gives [`Notice::PlayerClosed`].
    ///
    /// # Examples
    ///
    /// The host shares a new file, the session asks for a player, and
    /// attaching one adds the item and selects it.
    ///
    /// ```
    /// use app::client::session::{ClientInput, ClientSession, INITIAL_PINGS};
    /// use app::testing::{FakeGateway, FakePlayer, FixedFingerprinter, GatewayCall, ManualLocalClock};
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::Revision;
    /// use domain::time::{LocalInstant, Millis};
    /// use domain::view::RoomViewParts;
    /// use std::path::PathBuf;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let film = MediaFingerprint::parse("film")?;
    /// let item = MediaItem::new(film.clone(), MediaTitle::parse("Film")?, Millis(5_400_000))?;
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let gateway = Arc::new(FakeGateway::new(Ok(RoomViewParts {
    ///     disconnected: vec![],
    ///     code: RoomCode::parse("K7Q2XM")?,
    ///     me: MemberId(1),
    ///     host: MemberId(1),
    ///     revision: Revision(0),
    ///     members: vec![ana.clone()],
    ///     media: vec![],
    ///     active: None,
    ///     chat: vec![],
    /// })));
    /// let player = Arc::new(FakePlayer::new(Millis(5_400_000)));
    /// let mut session = ClientSession::create(
    ///     gateway.clone(),
    ///     ManualLocalClock::new(LocalInstant(1_000)),
    ///     FixedFingerprinter::new(film.clone()),
    ///     ana.name,
    /// )
    /// .await?;
    /// let share = ClientInput::Share { file: "film.mkv".into(), title: MediaTitle::parse("Film")? };
    /// assert_eq!(session.handle(share).await?, None);
    /// assert!(session.wants_player());
    ///
    /// assert_eq!(session.attach_player(player.clone()).await?, None);
    /// let calls = gateway.calls();
    /// assert_eq!(
    ///     calls[1 + INITIAL_PINGS..],
    ///     [GatewayCall::AddMedia(item), GatewayCall::SelectMedia(Some(film))]
    /// );
    /// assert_eq!(player.loaded(), vec![PathBuf::from("film.mkv")]);
    /// assert!(!session.wants_player());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// A file problem is a notice, not an error: a player that fails to load
    /// gives [`Notice::CannotWatch`], and the session forgets the copy so
    /// nothing asks for a player again. [`SessionError::Gateway`] if the
    /// connection is gone while adding the item.
    ///
    /// ```
    /// use app::client::ports::PlayerError;
    /// use app::client::session::{ClientInput, ClientSession, Notice, WatchError};
    /// use app::testing::{FakeGateway, FakePlayer, FixedFingerprinter, ManualLocalClock};
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::Revision;
    /// use domain::time::{LocalInstant, Millis};
    /// use domain::view::RoomViewParts;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let gateway = FakeGateway::new(Ok(RoomViewParts {
    ///     disconnected: vec![],
    ///     code: RoomCode::parse("K7Q2XM")?,
    ///     me: MemberId(1),
    ///     host: MemberId(1),
    ///     revision: Revision(0),
    ///     members: vec![ana.clone()],
    ///     media: vec![],
    ///     active: None,
    ///     chat: vec![],
    /// }));
    /// let player = Arc::new(FakePlayer::new(Millis(5_400_000)));
    /// player.fail_load();
    /// let mut session = ClientSession::create(
    ///     gateway,
    ///     ManualLocalClock::new(LocalInstant(1_000)),
    ///     FixedFingerprinter::new(MediaFingerprint::parse("film")?),
    ///     ana.name,
    /// )
    /// .await?;
    /// let share = ClientInput::Share { file: "film.mkv".into(), title: MediaTitle::parse("Film")? };
    /// session.handle(share).await?;
    ///
    /// let notice = session.attach_player(player).await?;
    /// assert!(matches!(
    ///     notice,
    ///     Some(Notice::CannotWatch(WatchError::Player(PlayerError::Failed(_))))
    /// ));
    /// assert!(!session.has_player());
    /// assert!(!session.wants_player());
    /// assert_eq!(session.local_media(), None);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn attach_player(&mut self, player: P) -> Result<Option<Notice>, SessionError> {
        self.player = Some(player);
        self.loaded = None;
        self.echo = EchoFilter::new();
        let result = async {
            let notice = self.load_copy().await?;
            if notice.is_none() && self.online {
                self.correct().await?;
            }
            Ok(notice)
        }
        .await;
        self.absorb_exit(result).await
    }

    /// The player could not be started: tells the user and stops asking for
    /// one until `OpenPlayer`, a new share or pick, or a new active item.
    #[must_use]
    pub fn player_failed(&mut self, error: PlayerError) -> Notice {
        self.dismissed = true;
        self.pending_share = None;
        Notice::CannotWatch(error.into())
    }

    /// Processes one input: applies it, then corrects the player toward the
    /// room (except after a player event). Returns a notice for the user,
    /// if there is one. Never waits for a server reply.
    ///
    /// # Examples
    ///
    /// A remote play arrives while the player sits at 0: the session seeks
    /// to where the room is and resumes.
    ///
    /// ```
    /// use app::client::ports::ServerEvent;
    /// use app::client::session::{ClientInput, ClientSession, };
    /// use app::testing::{FakeGateway, FakePlayer, FixedFingerprinter, ManualLocalClock};
    /// use domain::echo::PlayerCommand;
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::playback::PlaybackState;
    /// use domain::room::{ActiveMedia, Revision};
    /// use domain::time::{LocalInstant, Millis, ServerInstant};
    /// use domain::view::{RoomUpdate, RoomViewParts};
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let film = MediaFingerprint::parse("film")?;
    /// let item = MediaItem::new(film.clone(), MediaTitle::parse("Film")?, Millis(5_400_000))?;
    /// let bo = DisplayName::parse("Bo")?;
    /// let gateway = FakeGateway::new(Ok(RoomViewParts {
    ///     disconnected: vec![],
    ///     code: RoomCode::parse("K7Q2XM")?,
    ///     me: MemberId(2),
    ///     host: MemberId(1),
    ///     revision: Revision(4),
    ///     members: vec![
    ///         Member { id: MemberId(1), name: DisplayName::parse("Ana")? },
    ///         Member { id: MemberId(2), name: bo.clone() },
    ///     ],
    ///     media: vec![item],
    ///     active: Some(ActiveMedia::new(film.clone(), PlaybackState::paused(Millis(0), Millis(5_400_000))?)),
    ///     chat: vec![],
    /// }));
    /// let player = Arc::new(FakePlayer::new(Millis(5_400_000)));
    /// let clock = Arc::new(ManualLocalClock::new(LocalInstant(1_000)));
    /// let mut session = ClientSession::join(
    ///     gateway,
    ///     clock.clone(),
    ///     FixedFingerprinter::new(film.clone()),
    ///     RoomCode::parse("K7Q2XM")?,
    ///     bo,
    /// )
    /// .await?;
    /// session.handle(ClientInput::PickCopy("film.mkv".into())).await?;
    /// session.attach_player(player.clone()).await?;
    ///
    /// // A ping answered 200 ms later: offset 49_020 (server - local).
    /// clock.set(LocalInstant(1_200));
    /// let pong = ServerEvent::Pong { sent: LocalInstant(1_000), server: ServerInstant(50_120) };
    /// session.handle(ClientInput::Server(pong)).await?;
    ///
    /// // The room plays from 0 since server time 50_000; locally that is 10_980,
    /// // when the room's position is 10_000.
    /// clock.set(LocalInstant(10_980));
    /// let playing = PlaybackState::playing(Millis(0), ServerInstant(50_000), Millis(5_400_000))?;
    /// let update = RoomUpdate::PlaybackChanged {
    ///     active: Some(ActiveMedia::new(film, playing)),
    ///     revision: Revision(5),
    /// };
    /// let notice = session.handle(ClientInput::Server(ServerEvent::Update(update))).await?;
    /// assert_eq!(notice, None);
    /// assert_eq!(player.commands(), vec![PlayerCommand::Seek(Millis(10_000)), PlayerCommand::Resume]);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// While the gateway reconnects, the player is paused to match the
    /// server's auto-pause, and the session sends nothing until `Rejoined`.
    ///
    /// ```
    /// use app::client::ports::ServerEvent;
    /// use app::client::session::{ClientInput, ClientSession, Notice};
    /// use app::testing::{FakeGateway, FakePlayer, FixedFingerprinter, ManualLocalClock};
    /// use domain::drift::PlayerStatus;
    /// use domain::echo::PlayerCommand;
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::playback::PlaybackState;
    /// use domain::room::{ActiveMedia, Revision};
    /// use domain::time::{LocalInstant, Millis};
    /// use domain::view::RoomViewParts;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let film = MediaFingerprint::parse("film")?;
    /// let item = MediaItem::new(film.clone(), MediaTitle::parse("Film")?, Millis(5_400_000))?;
    /// let bo = DisplayName::parse("Bo")?;
    /// let parts = RoomViewParts {
    ///     disconnected: vec![],
    ///     code: RoomCode::parse("K7Q2XM")?,
    ///     me: MemberId(2),
    ///     host: MemberId(1),
    ///     revision: Revision(4),
    ///     members: vec![
    ///         Member { id: MemberId(1), name: DisplayName::parse("Ana")? },
    ///         Member { id: MemberId(2), name: bo.clone() },
    ///     ],
    ///     media: vec![item],
    ///     active: Some(ActiveMedia::new(film.clone(), PlaybackState::paused(Millis(0), Millis(5_400_000))?)),
    ///     chat: vec![],
    /// };
    /// let player = Arc::new(FakePlayer::new(Millis(5_400_000)));
    /// let mut session = ClientSession::join(
    ///     FakeGateway::new(Ok(parts.clone())),
    ///     ManualLocalClock::new(LocalInstant(1_000)),
    ///     FixedFingerprinter::new(film),
    ///     RoomCode::parse("K7Q2XM")?,
    ///     bo,
    /// )
    /// .await?;
    /// session.handle(ClientInput::PickCopy("film.mkv".into())).await?;
    /// session.attach_player(player.clone()).await?;
    ///
    /// // The player was playing when the connection dropped.
    /// player.set_status(PlayerStatus { position: Millis(500), paused: false, seeking: false });
    /// let lost = session.handle(ClientInput::Server(ServerEvent::ConnectionLost)).await?;
    /// assert_eq!(lost, Some(Notice::ConnectionLost));
    /// assert!(!session.is_online());
    /// assert_eq!(player.commands(), vec![PlayerCommand::Pause]);
    ///
    /// let back = session.handle(ClientInput::Server(ServerEvent::Rejoined(parts))).await?;
    /// assert_eq!(back, Some(Notice::Rejoined));
    /// assert!(session.is_online());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Any [`SessionError`]: the connection or player is gone, or the view
    /// can't follow the server's updates (a missed revision). The session
    /// can't continue after an error.
    pub async fn handle(&mut self, input: ClientInput) -> Result<Option<Notice>, SessionError> {
        let result = self.step(input).await;
        self.absorb_exit(result).await
    }

    /// A player call that found the player gone means the user closed it.
    async fn absorb_exit(
        &mut self,
        result: Result<Option<Notice>, SessionError>,
    ) -> Result<Option<Notice>, SessionError> {
        match result {
            Err(SessionError::Player(PlayerError::Exited)) if self.player.is_some() => {
                self.player_closed().await
            }
            other => other,
        }
    }

    async fn step(&mut self, input: ClientInput) -> Result<Option<Notice>, SessionError> {
        let notice = match input {
            ClientInput::Player(event) => {
                if self.player.is_none() {
                    return Ok(None);
                }
                self.on_player_event(event).await?;
                return Ok(None); // no correction after
            }
            ClientInput::PlayerExited => {
                if self.player.is_none() {
                    return Ok(None); // stale
                }
                return self.player_closed().await; // no correction after
            }
            ClientInput::Server(ServerEvent::Disconnected) => {
                return Err(GatewayError::Disconnected.into());
            }
            ClientInput::Server(ServerEvent::ConnectionLost) => {
                self.online = false;
                if let Some(player) = &self.player {
                    let status = player.status().await?;
                    if !status.paused {
                        self.echo.expect(PlayerCommand::Pause, self.clock.now());
                        player.command(PlayerCommand::Pause).await?;
                    }
                }
                return Ok(Some(Notice::ConnectionLost));
            }
            ClientInput::Server(ServerEvent::Rejoined(parts)) => {
                let before = self.view.active().map(|a| a.fingerprint().clone());
                self.view = RoomView::new(parts)?;
                self.pending = PendingRequests::new();
                self.online = true;
                self.ping_burst().await?;
                let changed = self.on_active_change(before).await?;
                if changed.is_some() {
                    changed
                } else {
                    match (self.view.active(), &self.copy) {
                        (Some(active), Some(copy)) if *active.fingerprint() != copy.fingerprint => {
                            Some(Notice::MediaMismatch {
                                active: active.fingerprint().clone(),
                            })
                        }
                        _ => Some(Notice::Rejoined),
                    }
                }
            }
            ClientInput::Request(_)
            | ClientInput::SelectMedia(_)
            | ClientInput::Chat(_)
            | ClientInput::Share { .. }
                if !self.online =>
            {
                return Ok(Some(Notice::NotConnected));
            }
            ClientInput::Server(ServerEvent::Update(update)) => self.on_update(update).await?,
            ClientInput::Server(ServerEvent::Accepted { revision }) => {
                self.pending.accepted(revision);
                None
            }
            ClientInput::Server(ServerEvent::Rejected(rejection)) => {
                self.pending.rejected();
                Some(Notice::Rejected(rejection))
            }
            ClientInput::Server(ServerEvent::Pong { sent, server }) => {
                self.on_pong(sent, server);
                None
            }
            ClientInput::Request(intent) => {
                self.gateway.send_intent(intent).await?;
                self.pending.sent();
                None
            }
            ClientInput::SelectMedia(fingerprint) => {
                self.gateway.select_media(fingerprint).await?;
                self.pending.sent();
                None
            }
            ClientInput::Share { file, title } => {
                if !self.view.is_host() {
                    return Ok(Some(Notice::Rejected(Rejection {
                        reason: RejectReason::NotHost,
                        message: "only the host can share a file".into(),
                    })));
                }
                let fingerprint = match self.fingerprinter.fingerprint(&file).await {
                    Ok(fingerprint) => fingerprint,
                    Err(e) => return Ok(Some(Notice::CannotWatch(e.into()))),
                };
                self.copy = Some(LocalCopy {
                    path: file,
                    fingerprint: fingerprint.clone(),
                });
                self.dismissed = false;
                if self
                    .view
                    .media()
                    .iter()
                    .any(|m| *m.fingerprint() == fingerprint)
                {
                    self.pending_share = None;
                    self.gateway.select_media(Some(fingerprint)).await?;
                    self.pending.sent();
                } else {
                    self.pending_share = Some(title);
                }
                self.load_copy().await?
            }
            ClientInput::PickCopy(file) => {
                let fingerprint = match self.fingerprinter.fingerprint(&file).await {
                    Ok(fingerprint) => fingerprint,
                    Err(e) => return Ok(Some(Notice::CannotWatch(e.into()))),
                };
                self.copy = Some(LocalCopy {
                    path: file,
                    fingerprint: fingerprint.clone(),
                });
                self.dismissed = false;
                self.pending_share = None;
                match self.view.active().map(|a| a.fingerprint().clone()) {
                    Some(active) if active != fingerprint => {
                        self.close_player();
                        Some(Notice::MediaMismatch { active })
                    }
                    Some(_) => self.load_copy().await?,
                    None => None,
                }
            }
            ClientInput::OpenPlayer => {
                self.dismissed = false;
                None
            }
            ClientInput::Server(ServerEvent::Chat(message)) => {
                match self.view.receive_chat(message.clone()) {
                    Applied::Applied => {
                        if message.author != self.view.me()
                            && let Some(player) = &self.player
                        {
                            let overlay = overlay_text(&message);
                            match player.show_text(&overlay, CHAT_OVERLAY).await {
                                Err(PlayerError::Exited) => return Err(PlayerError::Exited.into()),
                                // Cosmetic: a failed overlay never ends the session.
                                Ok(()) | Err(PlayerError::Failed(_)) => {}
                            }
                        }
                        Some(Notice::Chat(message))
                    }
                    Applied::Stale => None,
                }
            }
            ClientInput::Chat(text) => {
                self.gateway.send_chat(text).await?;
                self.pending.sent(); // its accepted/error is counted like any reply
                None
            }
            ClientInput::Tick => {
                if self.online {
                    self.maybe_ping().await?;
                }
                None
            }
        };
        if !self.online {
            return Ok(notice);
        }
        self.correct().await?;
        Ok(notice)
    }

    /// Leaves the room by closing the connection.
    pub async fn leave(self) {
        self.gateway.leave().await;
    }

    /// The client's copy of the room.
    #[must_use]
    pub fn view(&self) -> &RoomView {
        &self.view
    }

    /// The current clock offset estimate, once a pong has arrived.
    #[must_use]
    pub fn offset(&self) -> Option<ClockOffset> {
        self.offset
    }

    /// The room's position now, by the local clock and the offset estimate:
    /// what the window shows. `None` without an active item or before the
    /// first pong.
    ///
    /// Local now plus the offset is server now; the active item's playback
    /// state gives the position at that instant.
    ///
    /// ```
    /// use app::client::ports::ServerEvent;
    /// use app::client::session::{ClientInput, ClientSession, };
    /// use app::testing::{FakeGateway, FakePlayer, FixedFingerprinter, ManualLocalClock};
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::playback::PlaybackState;
    /// use domain::room::{ActiveMedia, Revision};
    /// use domain::time::{LocalInstant, Millis, ServerInstant};
    /// use domain::view::RoomViewParts;
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let film = MediaFingerprint::parse("film")?;
    /// let item = MediaItem::new(film.clone(), MediaTitle::parse("Film")?, Millis(5_400_000))?;
    /// let bo = DisplayName::parse("Bo")?;
    /// let playing = PlaybackState::playing(Millis(0), ServerInstant(50_000), Millis(5_400_000))?;
    /// let gateway = FakeGateway::new(Ok(RoomViewParts {
    ///     disconnected: vec![],
    ///     code: RoomCode::parse("K7Q2XM")?,
    ///     me: MemberId(2),
    ///     host: MemberId(1),
    ///     revision: Revision(4),
    ///     members: vec![
    ///         Member { id: MemberId(1), name: DisplayName::parse("Ana")? },
    ///         Member { id: MemberId(2), name: bo.clone() },
    ///     ],
    ///     media: vec![item],
    ///     active: Some(ActiveMedia::new(film.clone(), playing)),
    ///     chat: vec![],
    /// }));
    /// let clock = Arc::new(ManualLocalClock::new(LocalInstant(1_000)));
    /// let mut session = ClientSession::join(
    ///     gateway,
    ///     clock.clone(),
    ///     FixedFingerprinter::new(film),
    ///     RoomCode::parse("K7Q2XM")?,
    ///     bo,
    /// )
    /// .await?;
    /// session.handle(ClientInput::PickCopy("film.mkv".into())).await?;
    /// session.attach_player(Arc::new(FakePlayer::new(Millis(5_400_000)))).await?;
    ///
    /// // No pong yet, so no offset and no position.
    /// assert_eq!(session.room_position(), None);
    ///
    /// // A pong sent at local 1_000, answered at server 50_000: offset 49_000.
    /// let pong = ServerEvent::Pong { sent: LocalInstant(1_000), server: ServerInstant(50_000) };
    /// session.handle(ClientInput::Server(pong)).await?;
    ///
    /// // Ten seconds later (local 11_000 is server 60_000), the room is at 10_000.
    /// clock.set(LocalInstant(11_000));
    /// assert_eq!(session.room_position(), Some(Millis(10_000)));
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn room_position(&self) -> Option<Millis> {
        let offset = self.offset?;
        let active = self.view.active()?;
        Some(
            active
                .playback()
                .position_at(offset.to_server(self.clock.now())),
        )
    }

    /// The fingerprint of the user's own copy, if they shared or picked one.
    #[must_use]
    pub fn local_media(&self) -> Option<&MediaFingerprint> {
        self.copy.as_ref().map(|copy| &copy.fingerprint)
    }

    /// Whether the room's active item is the user's copy (the player
    /// follows the room only then). False without a copy.
    #[must_use]
    pub fn active_is_local(&self) -> bool {
        match (self.view.active(), &self.copy) {
            (Some(active), Some(copy)) => *active.fingerprint() == copy.fingerprint,
            _ => false,
        }
    }

    /// Whether a player is attached.
    #[must_use]
    pub fn has_player(&self) -> bool {
        self.player.is_some()
    }

    /// Whether the caller should open a player and `attach_player` it: there
    /// is none, the user hasn't closed it, and there is a copy that matches
    /// the active item or is about to be shared.
    #[must_use]
    pub fn wants_player(&self) -> bool {
        self.player.is_none()
            && !self.dismissed
            && self.copy.is_some()
            && (self.active_is_local() || self.pending_share.is_some())
    }

    /// Whether the connection to the server is up (false while the gateway reconnects).
    #[must_use]
    pub fn is_online(&self) -> bool {
        self.online
    }

    fn build(
        gateway: G,
        clock: C,
        fingerprinter: F,
        view: RoomView,
        last_ping: LocalInstant,
    ) -> Self {
        ClientSession {
            gateway,
            clock,
            fingerprinter,
            player: None,
            copy: None,
            loaded: None,
            pending_share: None,
            dismissed: false,
            view,
            echo: EchoFilter::new(),
            pending: PendingRequests::new(),
            samples: Vec::new(),
            offset: None,
            last_ping,
            online: true,
        }
    }

    async fn ping_burst(&mut self) -> Result<(), SessionError> {
        let now = self.clock.now();
        for _ in 0..INITIAL_PINGS {
            self.gateway.ping(now).await?;
        }
        self.last_ping = now;
        Ok(())
    }

    async fn on_update(&mut self, update: RoomUpdate) -> Result<Option<Notice>, SessionError> {
        let before = self.view.active().map(|a| a.fingerprint().clone());
        let presence = match &update {
            RoomUpdate::MemberDisconnected { member, .. } => Some((*member, true)),
            RoomUpdate::MemberReconnected { member, .. } => Some((*member, false)),
            _ => None,
        };
        let who = presence.and_then(|(id, dropped)| {
            self.view
                .members()
                .iter()
                .find(|m| m.id == id)
                .cloned()
                .map(|m| (m, dropped))
        });
        self.view.apply(update)?;
        if let Some((member, dropped)) = who {
            return Ok(Some(if dropped {
                Notice::MemberDropped { member }
            } else {
                Notice::MemberBack { member }
            }));
        }
        self.on_active_change(before).await
    }

    /// The active item changed from `before`: reopen for a new item, load a
    /// matching copy, or close the player.
    async fn on_active_change(
        &mut self,
        before: Option<MediaFingerprint>,
    ) -> Result<Option<Notice>, SessionError> {
        let after = self.view.active().map(|a| a.fingerprint().clone());
        if after == before {
            return Ok(None);
        }
        self.dismissed = false;
        match (&after, &self.copy) {
            (Some(fp), Some(copy)) if copy.fingerprint == *fp => self.load_copy().await,
            (Some(fp), Some(_)) => {
                self.close_player();
                Ok(Some(Notice::MediaMismatch { active: fp.clone() }))
            }
            _ => {
                // Stopped sharing, or no copy picked yet.
                self.close_player();
                Ok(None)
            }
        }
    }

    /// Loads the copy into the open player when it should play and isn't
    /// loaded; finishes a pending share.
    async fn load_copy(&mut self) -> Result<Option<Notice>, SessionError> {
        if !(self.active_is_local() || self.pending_share.is_some()) {
            return Ok(None);
        }
        let (Some(player), Some(copy)) = (self.player.as_ref(), self.copy.as_ref()) else {
            return Ok(None);
        };
        if self.loaded.as_ref() == Some(&copy.fingerprint) {
            return Ok(None);
        }
        let (path, fingerprint) = (copy.path.clone(), copy.fingerprint.clone());
        let result = player.load(&path).await;
        let duration = match result {
            Ok(duration) => duration,
            Err(PlayerError::Exited) => return Err(PlayerError::Exited.into()), // closed: absorb_exit
            Err(e) => return Ok(Some(self.drop_copy(e.into()))),
        };
        self.loaded = Some(fingerprint.clone());
        self.echo = EchoFilter::new();
        if let Some(title) = self.pending_share.take() {
            let item = match MediaItem::new(fingerprint.clone(), title, duration) {
                Ok(item) => item,
                Err(e) => return Ok(Some(self.drop_copy(e.into()))),
            };
            self.gateway.add_media(item).await?;
            self.pending.sent();
            self.gateway.select_media(Some(fingerprint)).await?;
            self.pending.sent();
        }
        Ok(None)
    }

    /// The copy can't be played: forget it and close the player (so the loop
    /// won't reopen it).
    fn drop_copy(&mut self, error: WatchError) -> Notice {
        self.copy = None;
        self.pending_share = None;
        self.close_player();
        Notice::CannotWatch(error)
    }

    /// Dropping the player closes it.
    fn close_player(&mut self) {
        self.player = None;
        self.loaded = None;
    }

    async fn player_closed(&mut self) -> Result<Option<Notice>, SessionError> {
        self.close_player();
        self.dismissed = true;
        self.pending_share = None;
        let playing = self
            .view
            .active()
            .is_some_and(|a| matches!(a.playback().phase(), Phase::Playing { .. }));
        if self.online && self.active_is_local() && playing {
            self.gateway.send_intent(PlaybackIntent::Pause).await?;
            self.pending.sent();
        }
        Ok(Some(Notice::PlayerClosed))
    }

    fn on_pong(&mut self, sent: LocalInstant, server: ServerInstant) {
        let received = self.clock.now();
        // A monotonic clock never runs backwards; drop a sample that claims it did.
        let Ok(sample) = TimeSample::new(sent, server, received) else {
            return;
        };
        self.samples.push(sample);
        if self.samples.len() > MAX_SAMPLES {
            self.samples.remove(0);
        }
        self.offset = ClockOffset::estimate(&self.samples);
    }

    async fn maybe_ping(&mut self) -> Result<(), SessionError> {
        let now = self.clock.now();
        if now.saturating_since(self.last_ping) >= PING_INTERVAL {
            self.gateway.ping(now).await?;
            self.last_ping = now;
        }
        Ok(())
    }

    async fn on_player_event(&mut self, event: PlayerEvent) -> Result<(), SessionError> {
        let now = self.clock.now();
        if self.echo.classify(event, now) == Origin::Echo {
            return Ok(());
        }
        if !self.online {
            return Ok(());
        }
        if !self.active_is_local() {
            return Ok(()); // the player isn't following the room
        }
        self.gateway.send_intent(event.intent()).await?;
        self.pending.sent();
        Ok(())
    }

    /// Drift correction: nudge the player toward the room, unless a command's
    /// echo or one of our own requests is still unresolved. Does nothing
    /// without a player.
    async fn correct(&mut self) -> Result<(), SessionError> {
        let Some(player) = &self.player else {
            return Ok(());
        };
        let now = self.clock.now();
        self.echo.expire(now);
        if self.echo.pending() > 0 || !self.pending.is_settled(self.view.revision()) {
            return Ok(());
        }
        let fix = match self.view.active() {
            Some(active) if self.loaded.as_ref() == Some(active.fingerprint()) => {
                let Some(offset) = self.offset else {
                    return Ok(()); // no clock estimate yet
                };
                let target = *active.playback(); // Copy: no borrow of the view across the await
                let status = player.status().await?;
                correction(&target, &offset, now, status)
            }
            // Nothing to follow (no active item, or another file): hold the player paused.
            _ => {
                let status = player.status().await?;
                Correction {
                    seek: None,
                    pause: (!status.paused).then_some(true),
                }
            }
        };
        for command in fix.commands() {
            self.echo.expect(command, now);
            player.command(command).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
