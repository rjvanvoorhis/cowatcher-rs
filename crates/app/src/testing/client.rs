//! In-memory implementations of the client ports.

use super::lock;
use crate::client::ports::{
    FingerprintError, GatewayError, LocalClock, MediaFingerprinter, MediaPlayer, PlayerError,
    SessionGateway,
};
use domain::chat::ChatText;
use domain::drift::PlayerStatus;
use domain::echo::PlayerCommand;
use domain::ids::RoomCode;
use domain::media::{MediaFingerprint, MediaItem};
use domain::member::DisplayName;
use domain::playback::PlaybackIntent;
use domain::time::{LocalInstant, Millis};
use domain::view::RoomViewParts;
use std::future::{Future, ready};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// A local clock that only moves when told to. A different type from
/// [`super::ManualClock`], so tests can skew the two clocks.
///
/// # Examples
///
/// ```
/// use app::client::ports::LocalClock;
/// use app::testing::ManualLocalClock;
/// use domain::time::{LocalInstant, Millis};
///
/// let clock = ManualLocalClock::new(LocalInstant(1_000));
/// clock.advance(Millis(250));
/// assert_eq!(clock.now(), LocalInstant(1_250));
/// clock.set(LocalInstant(7));
/// assert_eq!(clock.now(), LocalInstant(7));
/// clock.set(LocalInstant(u64::MAX));
/// clock.advance(Millis(1)); // saturates
/// assert_eq!(clock.now(), LocalInstant(u64::MAX));
/// ```
#[derive(Debug, Default)]
pub struct ManualLocalClock {
    now: AtomicU64,
}

impl ManualLocalClock {
    /// A clock reading `start`.
    #[must_use]
    pub fn new(start: LocalInstant) -> Self {
        ManualLocalClock {
            now: AtomicU64::new(start.0),
        }
    }

    /// Moves the clock to `to`.
    pub fn set(&self, to: LocalInstant) {
        self.now.store(to.0, Ordering::SeqCst);
    }

    /// Moves the clock forward by `by`, saturating at the maximum.
    pub fn advance(&self, by: Millis) {
        // The closure always returns `Some`, so `try_update` cannot fail.
        let _ = self
            .now
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                Some(n.saturating_add(by.0))
            });
    }
}

impl LocalClock for ManualLocalClock {
    fn now(&self) -> LocalInstant {
        LocalInstant(self.now.load(Ordering::SeqCst))
    }
}

/// One request a [`FakeGateway`] received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatewayCall {
    CreateRoom { name: DisplayName },
    JoinRoom { code: RoomCode, name: DisplayName },
    Intent(PlaybackIntent),
    AddMedia(MediaItem),
    SelectMedia(Option<MediaFingerprint>),
    Chat(ChatText),
    Ping(LocalInstant),
    Leave,
}

#[derive(Debug, Default)]
struct GatewayState {
    calls: Vec<GatewayCall>,
    disconnected: bool,
}

/// Records requests and answers `create_room`/`join_room` with a fixed reply.
///
/// # Examples
///
/// ```
/// use app::client::ports::{GatewayError, SessionGateway};
/// use app::testing::{FakeGateway, GatewayCall};
/// use domain::playback::PlaybackIntent;
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// let gateway = FakeGateway::new(Err(GatewayError::Disconnected));
/// gateway.send_intent(PlaybackIntent::Play).await.unwrap_or_default();
/// assert_eq!(gateway.calls(), vec![GatewayCall::Intent(PlaybackIntent::Play)]);
/// assert_eq!(gateway.take_calls().len(), 1);
/// assert!(gateway.calls().is_empty());
/// gateway.disconnect();
/// assert_eq!(gateway.send_intent(PlaybackIntent::Pause).await, Err(GatewayError::Disconnected));
/// gateway.leave().await;
/// assert_eq!(gateway.calls(), vec![GatewayCall::Leave]);
/// # }
/// ```
#[derive(Debug)]
pub struct FakeGateway {
    reply: Result<RoomViewParts, GatewayError>,
    state: Mutex<GatewayState>,
}

impl FakeGateway {
    /// A gateway whose `create_room` and `join_room` return `reply`.
    #[must_use]
    pub fn new(reply: Result<RoomViewParts, GatewayError>) -> Self {
        FakeGateway {
            reply,
            state: Mutex::new(GatewayState::default()),
        }
    }

    /// Every recorded call, in order.
    #[must_use]
    pub fn calls(&self) -> Vec<GatewayCall> {
        lock(&self.state).calls.clone()
    }

    /// Returns the recorded calls and clears them.
    #[must_use]
    pub fn take_calls(&self) -> Vec<GatewayCall> {
        std::mem::take(&mut lock(&self.state).calls)
    }

    /// From now on every method except `leave` fails with `Disconnected`.
    pub fn disconnect(&self) {
        lock(&self.state).disconnected = true;
    }

    fn record(&self, call: GatewayCall) -> Result<(), GatewayError> {
        let mut state = lock(&self.state);
        if state.disconnected {
            return Err(GatewayError::Disconnected);
        }
        state.calls.push(call);
        Ok(())
    }
}

impl SessionGateway for FakeGateway {
    fn create_room(
        &self,
        name: DisplayName,
    ) -> impl Future<Output = Result<RoomViewParts, GatewayError>> + Send {
        let result = self
            .record(GatewayCall::CreateRoom { name })
            .and_then(|()| self.reply.clone());
        ready(result)
    }

    fn join_room(
        &self,
        code: RoomCode,
        name: DisplayName,
    ) -> impl Future<Output = Result<RoomViewParts, GatewayError>> + Send {
        let result = self
            .record(GatewayCall::JoinRoom { code, name })
            .and_then(|()| self.reply.clone());
        ready(result)
    }

    fn send_intent(
        &self,
        intent: PlaybackIntent,
    ) -> impl Future<Output = Result<(), GatewayError>> + Send {
        ready(self.record(GatewayCall::Intent(intent)))
    }

    fn add_media(&self, item: MediaItem) -> impl Future<Output = Result<(), GatewayError>> + Send {
        ready(self.record(GatewayCall::AddMedia(item)))
    }

    fn select_media(
        &self,
        fingerprint: Option<MediaFingerprint>,
    ) -> impl Future<Output = Result<(), GatewayError>> + Send {
        ready(self.record(GatewayCall::SelectMedia(fingerprint)))
    }

    fn send_chat(&self, text: ChatText) -> impl Future<Output = Result<(), GatewayError>> + Send {
        ready(self.record(GatewayCall::Chat(text)))
    }

    fn ping(&self, sent: LocalInstant) -> impl Future<Output = Result<(), GatewayError>> + Send {
        ready(self.record(GatewayCall::Ping(sent)))
    }

    fn leave(&self) -> impl Future<Output = ()> + Send {
        lock(&self.state).calls.push(GatewayCall::Leave);
        ready(())
    }
}

#[derive(Debug)]
struct PlayerState {
    status: PlayerStatus,
    loaded: Vec<PathBuf>,
    commands: Vec<PlayerCommand>,
    shown: Vec<(String, Millis)>,
    show_text_fails: bool,
    load_fails: bool,
    exited: bool,
}

/// A player that records loads and commands and applies commands to its
/// status. It emits no events: tests hand `ClientInput::Player(..)` to the
/// session themselves.
///
/// # Examples
///
/// ```
/// use app::client::ports::{MediaPlayer, PlayerError};
/// use app::testing::FakePlayer;
/// use domain::echo::PlayerCommand;
/// use domain::time::Millis;
/// use std::path::Path;
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), PlayerError> {
/// let player = FakePlayer::new(Millis(90_000));
/// assert_eq!(player.load(Path::new("film.mkv")).await?, Millis(90_000));
/// player.command(PlayerCommand::Seek(Millis(5_000))).await?;
/// player.command(PlayerCommand::Resume).await?;
/// let status = player.status().await?;
/// assert_eq!((status.position, status.paused, status.seeking), (Millis(5_000), false, false));
/// assert_eq!(player.take_commands(), vec![PlayerCommand::Seek(Millis(5_000)), PlayerCommand::Resume]);
/// assert!(player.commands().is_empty());
/// assert_eq!(player.loaded(), vec![Path::new("film.mkv").to_path_buf()]);
/// player.show_text("Ana: hi", Millis(6_000)).await?;
/// assert_eq!(player.shown(), vec![("Ana: hi".to_owned(), Millis(6_000))]);
/// player.exit();
/// assert_eq!(player.status().await, Err(PlayerError::Exited));
/// assert_eq!(player.show_text("x", Millis(1)).await, Err(PlayerError::Exited));
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct FakePlayer {
    duration: Millis,
    state: Mutex<PlayerState>,
}

const PAUSED_AT_START: PlayerStatus = PlayerStatus {
    position: Millis(0),
    paused: true,
    seeking: false,
};

impl FakePlayer {
    /// A player whose loaded files last `duration`, paused at 0.
    #[must_use]
    pub fn new(duration: Millis) -> Self {
        FakePlayer {
            duration,
            state: Mutex::new(PlayerState {
                status: PAUSED_AT_START,
                loaded: Vec::new(),
                commands: Vec::new(),
                shown: Vec::new(),
                show_text_fails: false,
                load_fails: false,
                exited: false,
            }),
        }
    }

    /// Paths passed to `load`, in order.
    #[must_use]
    pub fn loaded(&self) -> Vec<PathBuf> {
        lock(&self.state).loaded.clone()
    }

    /// Commands received so far.
    #[must_use]
    pub fn commands(&self) -> Vec<PlayerCommand> {
        lock(&self.state).commands.clone()
    }

    /// Returns the received commands and clears them.
    #[must_use]
    pub fn take_commands(&self) -> Vec<PlayerCommand> {
        std::mem::take(&mut lock(&self.state).commands)
    }

    /// Texts passed to `show_text` with their durations, in order.
    #[must_use]
    pub fn shown(&self) -> Vec<(String, Millis)> {
        lock(&self.state).shown.clone()
    }

    /// From now on `show_text` fails with `Failed` (everything else still works).
    pub fn fail_show_text(&self) {
        lock(&self.state).show_text_fails = true;
    }

    /// From now on `load` fails with `Failed` without recording the path.
    pub fn fail_load(&self) {
        lock(&self.state).load_fails = true;
    }

    /// Overrides the status the player reports.
    pub fn set_status(&self, status: PlayerStatus) {
        lock(&self.state).status = status;
    }

    /// From now on every method fails with `Exited`.
    pub fn exit(&self) {
        lock(&self.state).exited = true;
    }
}

impl MediaPlayer for FakePlayer {
    fn load(&self, path: &Path) -> impl Future<Output = Result<Millis, PlayerError>> + Send {
        let mut state = lock(&self.state);
        let result = if state.exited {
            Err(PlayerError::Exited)
        } else if state.load_fails {
            Err(PlayerError::Failed("load".to_owned()))
        } else {
            state.loaded.push(path.to_path_buf());
            state.status = PAUSED_AT_START;
            Ok(self.duration)
        };
        ready(result)
    }

    fn status(&self) -> impl Future<Output = Result<PlayerStatus, PlayerError>> + Send {
        let state = lock(&self.state);
        ready(if state.exited {
            Err(PlayerError::Exited)
        } else {
            Ok(state.status)
        })
    }

    fn command(
        &self,
        command: PlayerCommand,
    ) -> impl Future<Output = Result<(), PlayerError>> + Send {
        let mut state = lock(&self.state);
        let result = if state.exited {
            Err(PlayerError::Exited)
        } else {
            state.commands.push(command);
            match command {
                PlayerCommand::Seek(to) => state.status.position = to,
                PlayerCommand::Pause => state.status.paused = true,
                PlayerCommand::Resume => state.status.paused = false,
            }
            Ok(())
        };
        ready(result)
    }

    fn show_text(
        &self,
        text: &str,
        duration: Millis,
    ) -> impl Future<Output = Result<(), PlayerError>> + Send {
        let mut state = lock(&self.state);
        let result = if state.exited {
            Err(PlayerError::Exited)
        } else if state.show_text_fails {
            Err(PlayerError::Failed("show_text".to_owned()))
        } else {
            state.shown.push((text.to_owned(), duration));
            Ok(())
        };
        ready(result)
    }
}

/// A fingerprinter that returns the same answer for any path, except paths
/// given their own answer with [`FixedFingerprinter::with`].
///
/// # Examples
///
/// ```
/// use app::client::ports::{FingerprintError, MediaFingerprinter};
/// use app::testing::FixedFingerprinter;
/// use domain::media::MediaFingerprint;
/// use std::path::Path;
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let fp = MediaFingerprint::parse("film")?;
/// let ok = FixedFingerprinter::new(fp.clone());
/// assert_eq!(ok.fingerprint(Path::new("any")).await, Ok(fp.clone()));
/// let other = MediaFingerprint::parse("other")?;
/// let two = ok.with("other.mkv", other.clone());
/// assert_eq!(two.fingerprint(Path::new("other.mkv")).await, Ok(other));
/// assert_eq!(two.fingerprint(Path::new("any")).await, Ok(fp));
/// let bad = FixedFingerprinter::failing("x");
/// assert_eq!(bad.fingerprint(Path::new("any")).await, Err(FingerprintError("x".into())));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct FixedFingerprinter {
    result: Result<MediaFingerprint, FingerprintError>,
    overrides: Vec<(PathBuf, MediaFingerprint)>,
}

impl FixedFingerprinter {
    /// Always returns `fingerprint`.
    #[must_use]
    pub fn new(fingerprint: MediaFingerprint) -> Self {
        FixedFingerprinter {
            result: Ok(fingerprint),
            overrides: Vec::new(),
        }
    }

    /// Always fails with `reason`.
    #[must_use]
    pub fn failing(reason: &str) -> Self {
        FixedFingerprinter {
            result: Err(FingerprintError(reason.into())),
            overrides: Vec::new(),
        }
    }

    /// From now on `path` fingerprints as `fingerprint`; other paths keep the default answer.
    #[must_use]
    pub fn with(mut self, path: impl Into<PathBuf>, fingerprint: MediaFingerprint) -> Self {
        self.overrides.push((path.into(), fingerprint));
        self
    }
}

impl MediaFingerprinter for FixedFingerprinter {
    fn fingerprint(
        &self,
        path: &Path,
    ) -> impl Future<Output = Result<MediaFingerprint, FingerprintError>> + Send {
        let found = self.overrides.iter().rev().find(|(p, _)| p == path);
        ready(match found {
            Some((_, fingerprint)) => Ok(fingerprint.clone()),
            None => self.result.clone(),
        })
    }
}
