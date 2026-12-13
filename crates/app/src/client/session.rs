//! The client's session in one joined room: applies room updates, forwards
//! genuine player actions as intents, corrects drift, and estimates the
//! server's clock offset. All of it shares one mutable state, so it is one
//! struct driven by one input enum rather than one struct per use case.

use super::ports::{
    FingerprintError, GatewayError, LocalClock, MediaFingerprinter, MediaPlayer, PlayerError,
    Rejection, ServerEvent, SessionGateway,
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
use domain::playback::PlaybackIntent;
use domain::room::ActiveMedia;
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

/// What the host supplies to create a room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateRequest {
    pub name: DisplayName,
    pub title: MediaTitle,
    pub file: PathBuf,
}

/// What a joiner supplies to join a room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRequest {
    pub code: RoomCode,
    pub name: DisplayName,
    pub file: PathBuf,
}

/// One client's session in one room.
pub struct ClientSession<G, P, C> {
    gateway: G,
    player: P,
    clock: C,
    view: RoomView,
    /// The loaded file's fingerprint.
    local: MediaFingerprint,
    echo: EchoFilter,
    pending: PendingRequests,
    samples: Vec<TimeSample>,
    offset: Option<ClockOffset>,
    last_ping: LocalInstant,
    /// False between `ConnectionLost` and `Rejoined`.
    online: bool,
}

impl<G: SessionGateway + Sync, P: MediaPlayer + Sync, C: LocalClock + Sync> ClientSession<G, P, C> {
    /// Creates a room, adds the local file as its item and selects it,
    /// then starts the clock pings. The player is loaded first (its duration
    /// is part of the item).
    ///
    /// # Examples
    ///
    /// ```
    /// use app::client::session::{ClientSession, CreateRequest, INITIAL_PINGS};
    /// use app::testing::{FakeGateway, FakePlayer, FixedFingerprinter, GatewayCall, ManualLocalClock};
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::room::Revision;
    /// use domain::time::{LocalInstant, Millis};
    /// use domain::view::RoomViewParts;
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
    /// let session = ClientSession::create(
    ///     gateway.clone(),
    ///     FakePlayer::new(Millis(5_400_000)),
    ///     ManualLocalClock::new(LocalInstant(1_000)),
    ///     FixedFingerprinter::new(film.clone()),
    ///     CreateRequest { name: ana.name.clone(), title: MediaTitle::parse("Film")?, file: "film.mkv".into() },
    /// )
    /// .await?;
    /// let mut expected = vec![
    ///     GatewayCall::CreateRoom { name: ana.name },
    ///     GatewayCall::AddMedia(item),
    ///     GatewayCall::SelectMedia(Some(film)),
    /// ];
    /// expected.extend(vec![GatewayCall::Ping(LocalInstant(1_000)); INITIAL_PINGS]);
    /// assert_eq!(gateway.calls(), expected);
    /// assert!(session.view().is_host());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`SessionError::Media`] if the player reports a zero duration (no
    /// gateway call is made), and the other variants when the player,
    /// fingerprinter, or gateway fail.
    ///
    /// ```
    /// use app::client::session::{ClientSession, CreateRequest, SessionError};
    /// use app::client::ports::GatewayError;
    /// use app::testing::{FakeGateway, FakePlayer, FixedFingerprinter, ManualLocalClock};
    /// use domain::media::{MediaError, MediaFingerprint, MediaTitle};
    /// use domain::member::DisplayName;
    /// use domain::time::{LocalInstant, Millis};
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let gateway = Arc::new(FakeGateway::new(Err(GatewayError::Disconnected)));
    /// let result = ClientSession::create(
    ///     gateway.clone(),
    ///     FakePlayer::new(Millis(0)),
    ///     ManualLocalClock::new(LocalInstant(1_000)),
    ///     FixedFingerprinter::new(MediaFingerprint::parse("film")?),
    ///     CreateRequest { name: DisplayName::parse("Ana")?, title: MediaTitle::parse("Film")?, file: "film.mkv".into() },
    /// )
    /// .await;
    /// assert!(matches!(result, Err(SessionError::Media(MediaError::ZeroDuration))));
    /// assert!(gateway.calls().is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn create<F: MediaFingerprinter + Sync>(
        gateway: G,
        player: P,
        clock: C,
        fingerprinter: F,
        request: CreateRequest,
    ) -> Result<Self, SessionError> {
        let duration = player.load(&request.file).await?;
        let local = fingerprinter.fingerprint(&request.file).await?;
        let item = MediaItem::new(local.clone(), request.title, duration)?;
        let parts = gateway.create_room(request.name).await?;
        let view = RoomView::new(parts)?;
        let last_ping = clock.now();
        let mut session = Self::build(gateway, player, clock, view, local, last_ping);
        session.gateway.add_media(item).await?;
        session.pending.sent();
        session
            .gateway
            .select_media(Some(session.local.clone()))
            .await?;
        session.pending.sent();
        session.ping_burst().await?;
        Ok(session)
    }

    /// Joins a room first and opens the local file second, so a wrong code
    /// fails before the player starts. Then starts the clock pings.
    ///
    /// # Examples
    ///
    /// ```
    /// use app::client::session::{ClientSession, INITIAL_PINGS, JoinRequest};
    /// use app::testing::{FakeGateway, FakePlayer, FixedFingerprinter, GatewayCall, ManualLocalClock};
    /// use domain::ids::{MemberId, RoomCode};
    /// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::member::{DisplayName, Member};
    /// use domain::playback::PlaybackState;
    /// use domain::room::{ActiveMedia, Revision};
    /// use domain::time::{LocalInstant, Millis};
    /// use domain::view::RoomViewParts;
    /// use std::path::PathBuf;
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
    /// let player = Arc::new(FakePlayer::new(Millis(5_400_000)));
    /// let session = ClientSession::join(
    ///     gateway.clone(),
    ///     player.clone(),
    ///     ManualLocalClock::new(LocalInstant(1_000)),
    ///     FixedFingerprinter::new(film),
    ///     JoinRequest { code: code.clone(), name: bo.clone(), file: "film.mkv".into() },
    /// )
    /// .await?;
    /// let mut expected = vec![GatewayCall::JoinRoom { code, name: bo }];
    /// expected.extend(vec![GatewayCall::Ping(LocalInstant(1_000)); INITIAL_PINGS]);
    /// assert_eq!(gateway.calls(), expected);
    /// assert_eq!(player.loaded(), vec![PathBuf::from("film.mkv")]);
    /// assert_eq!(session.offset(), None);
    /// assert!(session.active_is_local());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`SessionError::Gateway`] if the server refuses (the player is not
    /// loaded then), and the other variants when the snapshot, player, or
    /// fingerprinter fail.
    ///
    /// ```
    /// use app::client::ports::{GatewayError, RejectReason, Rejection};
    /// use app::client::session::{ClientSession, JoinRequest, SessionError};
    /// use app::testing::{FakeGateway, FakePlayer, FixedFingerprinter, ManualLocalClock};
    /// use domain::ids::RoomCode;
    /// use domain::media::MediaFingerprint;
    /// use domain::member::DisplayName;
    /// use domain::time::{LocalInstant, Millis};
    /// use std::sync::Arc;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let refusal = Rejection { reason: RejectReason::RoomNotFound, message: "no such room".into() };
    /// let player = Arc::new(FakePlayer::new(Millis(5_400_000)));
    /// let result = ClientSession::join(
    ///     Arc::new(FakeGateway::new(Err(GatewayError::Rejected(refusal)))),
    ///     player.clone(),
    ///     ManualLocalClock::new(LocalInstant(1_000)),
    ///     FixedFingerprinter::new(MediaFingerprint::parse("film")?),
    ///     JoinRequest { code: RoomCode::parse("K7Q2XM")?, name: DisplayName::parse("Bo")?, file: "film.mkv".into() },
    /// )
    /// .await;
    /// assert!(matches!(result, Err(SessionError::Gateway(GatewayError::Rejected(_)))));
    /// assert!(player.loaded().is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn join<F: MediaFingerprinter + Sync>(
        gateway: G,
        player: P,
        clock: C,
        fingerprinter: F,
        request: JoinRequest,
    ) -> Result<Self, SessionError> {
        let parts = gateway.join_room(request.code, request.name).await?;
        let view = RoomView::new(parts)?;
        // The room's item carries the duration; the player's is ignored.
        player.load(&request.file).await?;
        let local = fingerprinter.fingerprint(&request.file).await?;
        let last_ping = clock.now();
        let mut session = Self::build(gateway, player, clock, view, local, last_ping);
        session.ping_burst().await?;
        Ok(session)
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
    /// use app::client::session::{ClientInput, ClientSession, JoinRequest};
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
    ///     player.clone(),
    ///     clock.clone(),
    ///     FixedFingerprinter::new(film.clone()),
    ///     JoinRequest { code: RoomCode::parse("K7Q2XM")?, name: bo, file: "film.mkv".into() },
    /// )
    /// .await?;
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
    /// use app::client::session::{ClientInput, ClientSession, JoinRequest, Notice};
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
    ///     player.clone(),
    ///     ManualLocalClock::new(LocalInstant(1_000)),
    ///     FixedFingerprinter::new(film),
    ///     JoinRequest { code: RoomCode::parse("K7Q2XM")?, name: bo, file: "film.mkv".into() },
    /// )
    /// .await?;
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
        let notice = match input {
            ClientInput::Player(event) => {
                self.on_player_event(event).await?;
                return Ok(None); // no correction after
            }
            ClientInput::PlayerExited => return Err(PlayerError::Exited.into()),
            ClientInput::Server(ServerEvent::Disconnected) => {
                return Err(GatewayError::Disconnected.into());
            }
            ClientInput::Server(ServerEvent::ConnectionLost) => {
                self.online = false;
                let status = self.player.status().await?;
                if !status.paused {
                    self.echo.expect(PlayerCommand::Pause, self.clock.now());
                    self.player.command(PlayerCommand::Pause).await?;
                }
                return Ok(Some(Notice::ConnectionLost));
            }
            ClientInput::Server(ServerEvent::Rejoined(parts)) => {
                self.view = RoomView::new(parts)?;
                self.pending = PendingRequests::new();
                self.online = true;
                self.ping_burst().await?;
                match self.view.active().map(ActiveMedia::fingerprint) {
                    Some(fp) if *fp != self.local => {
                        Some(Notice::MediaMismatch { active: fp.clone() })
                    }
                    _ => Some(Notice::Rejoined),
                }
            }
            ClientInput::Request(_) | ClientInput::SelectMedia(_) | ClientInput::Chat(_)
                if !self.online =>
            {
                return Ok(Some(Notice::NotConnected));
            }
            ClientInput::Server(ServerEvent::Update(update)) => self.on_update(update)?,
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
            ClientInput::Server(ServerEvent::Chat(message)) => {
                match self.view.receive_chat(message.clone()) {
                    Applied::Applied => {
                        if message.author != self.view.me() {
                            let overlay = overlay_text(&message);
                            match self.player.show_text(&overlay, CHAT_OVERLAY).await {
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
    /// use app::client::session::{ClientInput, ClientSession, JoinRequest};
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
    ///     Arc::new(FakePlayer::new(Millis(5_400_000))),
    ///     clock.clone(),
    ///     FixedFingerprinter::new(film),
    ///     JoinRequest { code: RoomCode::parse("K7Q2XM")?, name: bo, file: "film.mkv".into() },
    /// )
    /// .await?;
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

    /// The loaded file's fingerprint.
    #[must_use]
    pub fn local_media(&self) -> &MediaFingerprint {
        &self.local
    }

    /// Whether the room's active item is the loaded file (the player
    /// follows the room only then).
    #[must_use]
    pub fn active_is_local(&self) -> bool {
        self.view
            .active()
            .is_some_and(|active| *active.fingerprint() == self.local)
    }

    /// Whether the connection to the server is up (false while the gateway reconnects).
    #[must_use]
    pub fn is_online(&self) -> bool {
        self.online
    }

    fn build(
        gateway: G,
        player: P,
        clock: C,
        view: RoomView,
        local: MediaFingerprint,
        last_ping: LocalInstant,
    ) -> Self {
        ClientSession {
            gateway,
            player,
            clock,
            view,
            local,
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

    fn on_update(&mut self, update: RoomUpdate) -> Result<Option<Notice>, SessionError> {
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
        let after = self.view.active().map(ActiveMedia::fingerprint);
        Ok(match after {
            Some(fp) if before.as_ref() != Some(fp) && *fp != self.local => {
                Some(Notice::MediaMismatch { active: fp.clone() })
            }
            _ => None,
        })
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
    /// echo or one of our own requests is still unresolved.
    async fn correct(&mut self) -> Result<(), SessionError> {
        let now = self.clock.now();
        self.echo.expire(now);
        if self.echo.pending() > 0 || !self.pending.is_settled(self.view.revision()) {
            return Ok(());
        }
        let fix = match self.view.active() {
            Some(active) if *active.fingerprint() == self.local => {
                let Some(offset) = self.offset else {
                    return Ok(()); // no clock estimate yet
                };
                let target = *active.playback(); // Copy: no borrow of the view across the await
                let status = self.player.status().await?;
                correction(&target, &offset, now, status)
            }
            // Nothing to follow (no active item, or another file): hold the player paused.
            _ => {
                let status = self.player.status().await?;
                Correction {
                    seek: None,
                    pause: (!status.paused).then_some(true),
                }
            }
        };
        for command in fix.commands() {
            self.echo.expect(command, now);
            self.player.command(command).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
