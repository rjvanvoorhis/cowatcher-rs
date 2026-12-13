//! Port traits the client-side session depends on.

use domain::chat::{ChatMessage, ChatText};
use domain::drift::PlayerStatus;
use domain::echo::PlayerCommand;
use domain::ids::RoomCode;
use domain::media::{MediaFingerprint, MediaItem};
use domain::member::DisplayName;
use domain::playback::PlaybackIntent;
use domain::room::Revision;
use domain::time::{LocalInstant, Millis, ServerInstant};
use domain::view::{RoomUpdate, RoomViewParts};
use std::future::Future;
use std::path::Path;
use std::sync::Arc;

/// The client's monotonic clock, in integer milliseconds. Never compared
/// with server time except through a `ClockOffset`.
pub trait LocalClock {
    /// The current local time.
    fn now(&self) -> LocalInstant;
}

impl<P: LocalClock + Sync> LocalClock for &P {
    fn now(&self) -> LocalInstant {
        (**self).now()
    }
}

impl<P: LocalClock + Send + Sync> LocalClock for Arc<P> {
    fn now(&self) -> LocalInstant {
        (**self).now()
    }
}

/// Why the server refused a request. Adapters map the protocol's error
/// codes: `room_not_found` -> `RoomNotFound`, `room_full` -> `RoomFull`,
/// `not_host` -> `NotHost`, `no_active_media` -> `NoActiveMedia`,
/// `invalid_request` -> `Invalid`, every other code -> `Internal` (they mean
/// a client bug or a server fault).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    RoomNotFound,
    RoomFull,
    NotHost,
    NoActiveMedia,
    Invalid,
    Internal,
}

/// A refusal from the server, with its human-readable message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct Rejection {
    pub reason: RejectReason,
    pub message: String,
}

/// Why a gateway call failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GatewayError {
    #[error("the server refused: {0}")]
    Rejected(Rejection),
    #[error("the connection to the server is closed")]
    Disconnected,
}

/// Something the server sent, delivered to the client's event loop in the
/// order it arrived on the wire (replies and broadcasts through one channel:
/// `accepted` must reach the loop before the broadcast that follows it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerEvent {
    /// A room change broadcast.
    Update(RoomUpdate),
    /// The reply to an accepted request.
    Accepted { revision: Revision },
    /// The reply to a refused request.
    Rejected(Rejection),
    /// `sent` is the ping's own local stamp, echoed back.
    Pong {
        sent: LocalInstant,
        server: ServerInstant,
    },
    /// A chat message broadcast (any member's, this client's own included).
    Chat(ChatMessage),
    /// The connection dropped while in a room; the gateway is reconnecting.
    /// Followed by exactly one `Rejoined` or `Disconnected`, with nothing in between.
    ConnectionLost,
    /// Back in the room after `ConnectionLost`, with a fresh snapshot.
    Rejoined(RoomViewParts),
    /// The connection is gone for good (outside a room, after a protocol
    /// violation, or the gateway gave up reconnecting).
    Disconnected,
}

/// The connection to the server. `create_room`/`join_room` wait for the
/// reply. Every other request returns once queued; its reply arrives later
/// as a [`ServerEvent`]. `Disconnected` once the connection is gone.
pub trait SessionGateway {
    /// Creates a room (no media) and returns the snapshot.
    fn create_room(
        &self,
        name: DisplayName,
    ) -> impl Future<Output = Result<RoomViewParts, GatewayError>> + Send;

    /// Joins a room and returns the snapshot.
    fn join_room(
        &self,
        code: RoomCode,
        name: DisplayName,
    ) -> impl Future<Output = Result<RoomViewParts, GatewayError>> + Send;

    /// Queues a playback intent.
    fn send_intent(
        &self,
        intent: PlaybackIntent,
    ) -> impl Future<Output = Result<(), GatewayError>> + Send;

    /// Queues adding a media item to the room (host only).
    fn add_media(&self, item: MediaItem) -> impl Future<Output = Result<(), GatewayError>> + Send;

    /// Queues an active-media selection.
    fn select_media(
        &self,
        fingerprint: Option<MediaFingerprint>,
    ) -> impl Future<Output = Result<(), GatewayError>> + Send;

    /// Queues a chat message. Its reply is `Accepted` (with the unchanged
    /// room revision) or `Rejected`, like any request.
    fn send_chat(&self, text: ChatText) -> impl Future<Output = Result<(), GatewayError>> + Send;

    /// Queues a time ping stamped `sent`.
    fn ping(&self, sent: LocalInstant) -> impl Future<Output = Result<(), GatewayError>> + Send;

    /// Closes the connection, which leaves the room. Never fails.
    fn leave(&self) -> impl Future<Output = ()> + Send;
}

impl<P: SessionGateway + Sync> SessionGateway for &P {
    fn create_room(
        &self,
        name: DisplayName,
    ) -> impl Future<Output = Result<RoomViewParts, GatewayError>> + Send {
        (**self).create_room(name)
    }
    fn join_room(
        &self,
        code: RoomCode,
        name: DisplayName,
    ) -> impl Future<Output = Result<RoomViewParts, GatewayError>> + Send {
        (**self).join_room(code, name)
    }
    fn send_intent(
        &self,
        intent: PlaybackIntent,
    ) -> impl Future<Output = Result<(), GatewayError>> + Send {
        (**self).send_intent(intent)
    }
    fn add_media(&self, item: MediaItem) -> impl Future<Output = Result<(), GatewayError>> + Send {
        (**self).add_media(item)
    }
    fn select_media(
        &self,
        fingerprint: Option<MediaFingerprint>,
    ) -> impl Future<Output = Result<(), GatewayError>> + Send {
        (**self).select_media(fingerprint)
    }
    fn send_chat(&self, text: ChatText) -> impl Future<Output = Result<(), GatewayError>> + Send {
        (**self).send_chat(text)
    }
    fn ping(&self, sent: LocalInstant) -> impl Future<Output = Result<(), GatewayError>> + Send {
        (**self).ping(sent)
    }
    fn leave(&self) -> impl Future<Output = ()> + Send {
        (**self).leave()
    }
}

impl<P: SessionGateway + Send + Sync> SessionGateway for Arc<P> {
    fn create_room(
        &self,
        name: DisplayName,
    ) -> impl Future<Output = Result<RoomViewParts, GatewayError>> + Send {
        (**self).create_room(name)
    }
    fn join_room(
        &self,
        code: RoomCode,
        name: DisplayName,
    ) -> impl Future<Output = Result<RoomViewParts, GatewayError>> + Send {
        (**self).join_room(code, name)
    }
    fn send_intent(
        &self,
        intent: PlaybackIntent,
    ) -> impl Future<Output = Result<(), GatewayError>> + Send {
        (**self).send_intent(intent)
    }
    fn add_media(&self, item: MediaItem) -> impl Future<Output = Result<(), GatewayError>> + Send {
        (**self).add_media(item)
    }
    fn select_media(
        &self,
        fingerprint: Option<MediaFingerprint>,
    ) -> impl Future<Output = Result<(), GatewayError>> + Send {
        (**self).select_media(fingerprint)
    }
    fn send_chat(&self, text: ChatText) -> impl Future<Output = Result<(), GatewayError>> + Send {
        (**self).send_chat(text)
    }
    fn ping(&self, sent: LocalInstant) -> impl Future<Output = Result<(), GatewayError>> + Send {
        (**self).ping(sent)
    }
    fn leave(&self) -> impl Future<Output = ()> + Send {
        (**self).leave()
    }
}

/// Why a player call failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlayerError {
    #[error("the player has exited")]
    Exited,
    #[error("player failure: {0}")]
    Failed(String),
}

/// The local media player. Its events (`PlayerEvent`) reach the client's
/// event loop as inputs, never through a callback.
pub trait MediaPlayer {
    /// Opens `path` paused at the start and returns its duration once known.
    fn load(&self, path: &Path) -> impl Future<Output = Result<Millis, PlayerError>> + Send;

    /// The player's current position and state.
    fn status(&self) -> impl Future<Output = Result<PlayerStatus, PlayerError>> + Send;

    /// Applies a seek, pause, or resume.
    fn command(
        &self,
        command: PlayerCommand,
    ) -> impl Future<Output = Result<(), PlayerError>> + Send;

    /// Shows `text` over the video for `duration` (an on-screen message; mpv's OSD).
    /// Purely cosmetic: callers may ignore `PlayerError::Failed`.
    fn show_text(
        &self,
        text: &str,
        duration: Millis,
    ) -> impl Future<Output = Result<(), PlayerError>> + Send;
}

impl<P: MediaPlayer + Sync> MediaPlayer for &P {
    fn load(&self, path: &Path) -> impl Future<Output = Result<Millis, PlayerError>> + Send {
        (**self).load(path)
    }
    fn status(&self) -> impl Future<Output = Result<PlayerStatus, PlayerError>> + Send {
        (**self).status()
    }
    fn command(
        &self,
        command: PlayerCommand,
    ) -> impl Future<Output = Result<(), PlayerError>> + Send {
        (**self).command(command)
    }
    fn show_text(
        &self,
        text: &str,
        duration: Millis,
    ) -> impl Future<Output = Result<(), PlayerError>> + Send {
        (**self).show_text(text, duration)
    }
}

impl<P: MediaPlayer + Send + Sync> MediaPlayer for Arc<P> {
    fn load(&self, path: &Path) -> impl Future<Output = Result<Millis, PlayerError>> + Send {
        (**self).load(path)
    }
    fn status(&self) -> impl Future<Output = Result<PlayerStatus, PlayerError>> + Send {
        (**self).status()
    }
    fn command(
        &self,
        command: PlayerCommand,
    ) -> impl Future<Output = Result<(), PlayerError>> + Send {
        (**self).command(command)
    }
    fn show_text(
        &self,
        text: &str,
        duration: Millis,
    ) -> impl Future<Output = Result<(), PlayerError>> + Send {
        (**self).show_text(text, duration)
    }
}

/// Why a file could not be fingerprinted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("cannot fingerprint the file: {0}")]
pub struct FingerprintError(pub String);

/// Computes a media file's fingerprint (the file is read by the adapter;
/// only the fingerprint goes further).
pub trait MediaFingerprinter {
    /// The fingerprint of the file at `path`.
    fn fingerprint(
        &self,
        path: &Path,
    ) -> impl Future<Output = Result<MediaFingerprint, FingerprintError>> + Send;
}

impl<P: MediaFingerprinter + Sync> MediaFingerprinter for &P {
    fn fingerprint(
        &self,
        path: &Path,
    ) -> impl Future<Output = Result<MediaFingerprint, FingerprintError>> + Send {
        (**self).fingerprint(path)
    }
}

impl<P: MediaFingerprinter + Send + Sync> MediaFingerprinter for Arc<P> {
    fn fingerprint(
        &self,
        path: &Path,
    ) -> impl Future<Output = Result<MediaFingerprint, FingerprintError>> + Send {
        (**self).fingerprint(path)
    }
}
