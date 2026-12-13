//! Client-side WebSocket adapter: implements `app::client::ports::SessionGateway`
//! over one connection, speaking the `protocol` crate's JSON messages.
//!
//! One task owns the socket. Replies and broadcasts reach the event receiver
//! in wire order. `wss://` uses rustls with built-in (webpki) roots.

mod connection;
mod mapping;

use app::client::ports::{GatewayError, ServerEvent, SessionGateway};
use connection::{Command, Waiter};
use domain::chat::ChatText;
use domain::ids::RoomCode;
use domain::media::{MediaFingerprint, MediaItem};
use domain::member::DisplayName;
use domain::playback::PlaybackIntent;
use domain::time::LocalInstant;
use domain::view::RoomViewParts;
use futures_util::{SinkExt, StreamExt};
use mapping::Outgoing;
use protocol::{ClientMessage, ErrorCode, PROTOCOL_VERSION, ServerMessage};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

/// How long `connect` may take, handshake and `hello` included.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Server events buffered for the client's loop. When it is full, the
/// socket stops being read (TCP backpressure; the server drops a member
/// 64 events behind).
pub const EVENT_BUFFER: usize = 64;
const COMMAND_BUFFER: usize = 32;
/// No inbound frame for this long while in a room means the connection is
/// lost. Mirrors the server's own idle timeout: three of the session's 10 s
/// pings.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// How long after noticing a loss the gateway keeps trying to rejoin. It is
/// the server's seat hold, `domain::room::RECONNECT_GRACE`: after that the
/// seat is gone and a rejoin cannot succeed.
pub const GIVE_UP_AFTER: Duration = Duration::from_millis(domain::room::RECONNECT_GRACE.0);

/// Reconnection timing. `Default` is production.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// No inbound frame for this long while in a room: the connection is lost.
    pub idle_timeout: Duration,
    /// Wait after the first failed attempt; doubles up to `max_retry`.
    pub first_retry: Duration,
    /// The longest wait between attempts.
    pub max_retry: Duration,
    /// Stop trying this long after the loss was noticed (the server's seat grace).
    pub give_up_after: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            idle_timeout: IDLE_TIMEOUT,
            first_retry: Duration::from_secs(1),
            max_retry: Duration::from_secs(15),
            give_up_after: GIVE_UP_AFTER,
        }
    }
}

/// Why `connect` failed.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("cannot connect: {0}")]
    WebSocket(#[from] tokio_tungstenite::tungstenite::Error),
    /// The server answered `hello` with `wrong_passphrase`.
    #[error("the server refused the passphrase")]
    WrongPassphrase,
    /// An `error` reply to `hello` (e.g. `unsupported_version`); its message.
    #[error("the server refused the connection: {0}")]
    Refused(String),
    /// Unparseable text, a binary frame, or any message but welcome/error.
    #[error("unexpected reply to hello: {0}")]
    Protocol(String),
    #[error("the server closed the connection during the handshake")]
    Closed,
    #[error("no answer from the server in time")]
    TimedOut,
}

/// The connection to the server. Created by [`WsGateway::connect`]. While in
/// a room it reconnects and rejoins by itself when the transport drops.
pub struct WsGateway {
    commands: mpsc::Sender<Command>,
}

type Handshaken =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub(crate) async fn handshake(
    url: &str,
    passphrase: Option<&str>,
) -> Result<Handshaken, ConnectError> {
    let (mut socket, _) = tokio_tungstenite::connect_async(url).await?;
    let hello = ClientMessage::Hello {
        protocol_version: PROTOCOL_VERSION,
        passphrase: passphrase.map(str::to_owned),
    };
    let json = serde_json::to_string(&hello)
        .map_err(|e| ConnectError::Protocol(format!("cannot encode hello: {e}")))?;
    socket.send(Message::Text(json.into())).await?;
    loop {
        match socket.next().await {
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            Some(Ok(Message::Text(text))) => {
                return match serde_json::from_str::<ServerMessage>(text.as_str()) {
                    Ok(ServerMessage::Welcome { .. }) => Ok(socket),
                    Ok(ServerMessage::Error {
                        code: ErrorCode::WrongPassphrase,
                        ..
                    }) => Err(ConnectError::WrongPassphrase),
                    Ok(ServerMessage::Error { message, .. }) => Err(ConnectError::Refused(message)),
                    Ok(other) => Err(ConnectError::Protocol(format!("{other:?}"))),
                    Err(e) => Err(ConnectError::Protocol(e.to_string())),
                };
            }
            Some(Ok(Message::Binary(_) | Message::Frame(_))) => {
                return Err(ConnectError::Protocol("unexpected frame".to_owned()));
            }
            Some(Ok(Message::Close(_))) | None => return Err(ConnectError::Closed),
            Some(Err(e)) => return Err(ConnectError::WebSocket(e)),
        }
    }
}

impl WsGateway {
    /// Connects, performs the WebSocket handshake and `hello`/`welcome`, and
    /// starts the socket task. Returns the gateway and the server events,
    /// which the composition root merges into the session's input stream.
    ///
    /// `passphrase` is sent in `hello`; pass `None` for a server without one.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// use adapter_ws_client::WsGateway;
    /// use app::client::ports::SessionGateway;
    /// use domain::ids::RoomCode;
    /// use domain::member::DisplayName;
    ///
    /// let (gateway, mut events) = WsGateway::connect("ws://127.0.0.1:7878/ws", Some("correct horse")).await?;
    /// let parts = gateway
    ///     .join_room(RoomCode::parse("K7Q2XM")?, DisplayName::parse("Bo")?)
    ///     .await?;
    /// println!("joined {}", parts.code);
    /// let _next = events.recv().await;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ConnectError::WebSocket`]: the TCP, TLS, or WebSocket handshake failed.
    /// - [`ConnectError::WrongPassphrase`]: the server refused the passphrase.
    /// - [`ConnectError::Refused`]: the server answered `hello` with an error.
    /// - [`ConnectError::Protocol`]: the reply to `hello` was not a `welcome`.
    /// - [`ConnectError::Closed`]: the server closed during the handshake.
    /// - [`ConnectError::TimedOut`]: no `welcome` within [`CONNECT_TIMEOUT`].
    pub async fn connect(
        url: &str,
        passphrase: Option<&str>,
    ) -> Result<(WsGateway, mpsc::Receiver<ServerEvent>), ConnectError> {
        Self::connect_with(url, passphrase, Timing::default()).await
    }

    /// Like [`WsGateway::connect`], with explicit reconnection [`Timing`]
    /// (tests use short ones).
    ///
    /// # Errors
    ///
    /// The same as [`WsGateway::connect`].
    pub async fn connect_with(
        url: &str,
        passphrase: Option<&str>,
        timing: Timing,
    ) -> Result<(WsGateway, mpsc::Receiver<ServerEvent>), ConnectError> {
        // rustls is built without a default crypto provider; without this the
        // first wss:// connect panics. `Err` only means one is already installed.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let socket = tokio::time::timeout(CONNECT_TIMEOUT, handshake(url, passphrase))
            .await
            .map_err(|_| ConnectError::TimedOut)??;
        let (commands_tx, commands_rx) = mpsc::channel(COMMAND_BUFFER);
        let (events_tx, events_rx) = mpsc::channel(EVENT_BUFFER);
        tokio::spawn(connection::run(
            socket,
            commands_rx,
            events_tx,
            url.to_owned(),
            passphrase.map(str::to_owned),
            timing,
        ));
        Ok((
            WsGateway {
                commands: commands_tx,
            },
            events_rx,
        ))
    }

    async fn request(
        &self,
        outgoing: Outgoing,
        waiter: Option<Waiter>,
    ) -> Result<(), GatewayError> {
        self.commands
            .send(Command::Request { outgoing, waiter })
            .await
            .map_err(|_| GatewayError::Disconnected)
    }
}

impl SessionGateway for WsGateway {
    async fn create_room(&self, name: DisplayName) -> Result<RoomViewParts, GatewayError> {
        let (waiter, reply) = oneshot::channel();
        self.request(Outgoing::CreateRoom { name }, Some(waiter))
            .await?;
        reply.await.map_err(|_| GatewayError::Disconnected)?
    }

    async fn join_room(
        &self,
        code: RoomCode,
        name: DisplayName,
    ) -> Result<RoomViewParts, GatewayError> {
        let (waiter, reply) = oneshot::channel();
        self.request(Outgoing::JoinRoom { code, name }, Some(waiter))
            .await?;
        reply.await.map_err(|_| GatewayError::Disconnected)?
    }

    async fn send_intent(&self, intent: PlaybackIntent) -> Result<(), GatewayError> {
        self.request(Outgoing::Intent(intent), None).await
    }

    async fn add_media(&self, item: MediaItem) -> Result<(), GatewayError> {
        self.request(Outgoing::AddMedia(item), None).await
    }

    async fn select_media(
        &self,
        fingerprint: Option<MediaFingerprint>,
    ) -> Result<(), GatewayError> {
        self.request(Outgoing::SelectMedia(fingerprint), None).await
    }

    async fn send_chat(&self, text: ChatText) -> Result<(), GatewayError> {
        self.request(Outgoing::Chat(text), None).await
    }

    async fn ping(&self, sent: LocalInstant) -> Result<(), GatewayError> {
        self.request(Outgoing::Ping(sent), None).await
    }

    /// Sends `leave_room` (the server frees the seat at once, rather than
    /// holding it for the grace period), then closes the connection.
    async fn leave(&self) {
        let (done, finished) = oneshot::channel();
        if self.commands.send(Command::Leave(done)).await.is_ok() {
            let _ = finished.await;
        }
    }
}
