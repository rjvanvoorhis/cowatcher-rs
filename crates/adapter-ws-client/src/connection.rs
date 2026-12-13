//! The socket task: one task owns the whole stream, so tungstenite can answer
//! Ping frames while the task reads.

use crate::mapping::{self, MappingError, Outgoing};
use crate::{CONNECT_TIMEOUT, ConnectError, Timing, handshake};
use app::client::ports::{GatewayError, Rejection, ServerEvent};
use domain::ids::MemberId;
use domain::media::MediaItem;
use domain::room::Revision;
use domain::time::{LocalInstant, ServerInstant};
use domain::view::{RoomUpdate, RoomViewParts};
use futures_util::{SinkExt, StreamExt};
use protocol::{ClientMessage, ErrorCode, ServerMessage};
use std::collections::HashMap;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, sleep, sleep_until, timeout};
use tokio_tungstenite::tungstenite::Error as WsError;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

/// How long `close` waits for the server to finish the close handshake.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) type Waiter = oneshot::Sender<Result<RoomViewParts, GatewayError>>;
pub(crate) type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub(crate) enum Command {
    /// `waiter` is `Some` only for create/join (their reply is awaited).
    Request {
        outgoing: Outgoing,
        waiter: Option<Waiter>,
    },
    Leave(oneshot::Sender<()>),
}

/// The request id of the `rejoin_room` sent on a fresh connection.
const REJOIN_REQUEST_ID: u64 = 1;

/// What a rejoin needs. The token is a secret: no `Debug`, never logged.
struct Seat {
    code: String,
    member_id: u64,
    token: String,
}

/// Per-connection state: request ids, callers awaiting a snapshot, and the
/// room's media list (for the active item's duration), plus the seat once a
/// room is created or joined.
#[derive(Default)]
struct Wire {
    last_id: u64,
    waiters: HashMap<u64, Waiter>,
    media: Vec<MediaItem>,
    seat: Option<Seat>,
}

#[derive(Debug, thiserror::Error)]
enum Violation {
    #[error("unparseable message: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Mapping(#[from] MappingError),
    #[error("reply to unknown request {0}")]
    UnknownRequest(u64),
    #[error("welcome after the handshake")]
    LateWelcome,
    #[error("unexpected frame")]
    Frame,
}

impl Wire {
    fn outbound(&mut self, outgoing: Outgoing, waiter: Option<Waiter>) -> ClientMessage {
        self.last_id += 1;
        let id = self.last_id;
        if let Some(waiter) = waiter {
            self.waiters.insert(id, waiter);
        }
        mapping::client_message(id, outgoing)
    }

    /// Remembers the added item (so a later `playback_changed` can name it)
    /// and reports it; a duplicate still reaches the view, which rejects it.
    fn media_added(
        &mut self,
        revision: u64,
        item: &protocol::MediaItemDto,
    ) -> Result<ServerEvent, Violation> {
        let item = mapping::media_item(item)?;
        if !self
            .media
            .iter()
            .any(|m| m.fingerprint() == item.fingerprint())
        {
            self.media.push(item.clone());
        }
        Ok(ServerEvent::Update(RoomUpdate::MediaAdded {
            item,
            revision: Revision(revision),
        }))
    }

    fn inbound(&mut self, text: &str) -> Result<Option<ServerEvent>, Violation> {
        let message: ServerMessage = serde_json::from_str(text)?;
        let event = match message {
            ServerMessage::Welcome { .. } => return Err(Violation::LateWelcome),
            ServerMessage::RoomCreated {
                request_id,
                member_id,
                room,
                reconnect_token,
            }
            | ServerMessage::RoomJoined {
                request_id,
                member_id,
                room,
                reconnect_token,
            } => {
                let waiter = self
                    .waiters
                    .remove(&request_id)
                    .ok_or(Violation::UnknownRequest(request_id))?;
                let parts = mapping::view_parts(member_id, &room)?;
                self.media.clone_from(&parts.media);
                self.seat = Some(Seat {
                    code: room.code.clone(),
                    member_id,
                    token: reconnect_token,
                });
                let _ = waiter.send(Ok(parts));
                return Ok(None);
            }
            ServerMessage::Error {
                request_id,
                code,
                message,
            } => {
                let rejection = Rejection {
                    reason: mapping::reject_reason(&code),
                    message,
                };
                if let Some(waiter) = request_id.and_then(|id| self.waiters.remove(&id)) {
                    let _ = waiter.send(Err(GatewayError::Rejected(rejection)));
                    return Ok(None);
                }
                ServerEvent::Rejected(rejection)
            }
            ServerMessage::Accepted { revision, .. } => ServerEvent::Accepted {
                revision: Revision(revision),
            },
            ServerMessage::TimePong {
                client_sent_ms,
                server_ms,
                ..
            } => ServerEvent::Pong {
                sent: LocalInstant(client_sent_ms),
                server: ServerInstant(server_ms),
            },
            ServerMessage::MemberJoined { revision, member } => {
                ServerEvent::Update(RoomUpdate::MemberJoined {
                    member: mapping::member(&member)?,
                    revision: Revision(revision),
                })
            }
            ServerMessage::MemberLeft {
                revision,
                member_id,
                host,
            } => ServerEvent::Update(RoomUpdate::MemberLeft {
                member: MemberId(member_id),
                host: MemberId(host),
                revision: Revision(revision),
            }),
            ServerMessage::MemberDisconnected {
                revision,
                member_id,
            } => ServerEvent::Update(RoomUpdate::MemberDisconnected {
                member: MemberId(member_id),
                revision: Revision(revision),
            }),
            ServerMessage::MemberReconnected {
                revision,
                member_id,
            } => ServerEvent::Update(RoomUpdate::MemberReconnected {
                member: MemberId(member_id),
                revision: Revision(revision),
            }),
            ServerMessage::MediaAdded { revision, item } => self.media_added(revision, &item)?,
            // Only answers our own `leave_room`, sent while the connection closes.
            ServerMessage::Left { .. } => return Ok(None),
            ServerMessage::ChatPosted { message } => {
                ServerEvent::Chat(mapping::chat_message(&message)?)
            }
            ServerMessage::PlaybackChanged { revision, active } => {
                ServerEvent::Update(RoomUpdate::PlaybackChanged {
                    active: active
                        .as_ref()
                        .map(|a| mapping::active(a, &self.media))
                        .transpose()?,
                    revision: Revision(revision),
                })
            }
        };
        Ok(Some(event))
    }
}

enum Input {
    Command(Option<Command>),
    Frame(Option<Result<Message, WsError>>),
    Idle,
}

enum End {
    Quiet(Option<oneshot::Sender<()>>),
    /// The transport failed: close, error, end of stream, a failed send, or idle.
    Lost,
    /// The server broke the protocol (a bug; never retried).
    Violation,
}

async fn send(socket: &mut Socket, message: &ClientMessage) -> bool {
    match serde_json::to_string(message) {
        Ok(json) => socket.send(Message::Text(json.into())).await.is_ok(),
        Err(_) => false,
    }
}

async fn close(socket: &mut Socket) {
    let _ = socket.close(None).await;
    let _ = timeout(CLOSE_TIMEOUT, async {
        while let Some(Ok(_)) = socket.next().await {}
    })
    .await;
}

/// Serves one connection until it ends.
async fn serve(
    socket: &mut Socket,
    wire: &mut Wire,
    commands: &mut mpsc::Receiver<Command>,
    events: &mpsc::Sender<ServerEvent>,
    timing: &Timing,
) -> End {
    let mut last_inbound = Instant::now();
    loop {
        let input = tokio::select! {
            command = commands.recv() => Input::Command(command),
            frame = socket.next() => Input::Frame(frame),
            () = sleep_until(last_inbound + timing.idle_timeout), if wire.seat.is_some() => Input::Idle,
        };
        match input {
            Input::Command(None) => return End::Quiet(None),
            Input::Command(Some(Command::Leave(done))) => {
                // Free the seat at once; a failed send just means it is already gone.
                let _ = send(socket, &wire.outbound(Outgoing::Leave, None)).await;
                return End::Quiet(Some(done));
            }
            Input::Command(Some(Command::Request { outgoing, waiter })) => {
                let message = wire.outbound(outgoing, waiter);
                if !send(socket, &message).await {
                    return End::Lost;
                }
            }
            Input::Idle => {
                tracing::warn!("no frame from the server for {:?}", timing.idle_timeout);
                return End::Lost;
            }
            Input::Frame(Some(Ok(frame))) => {
                last_inbound = Instant::now();
                match frame {
                    Message::Text(text) => match wire.inbound(text.as_str()) {
                        Ok(Some(event)) => {
                            if events.send(event).await.is_err() {
                                return End::Quiet(None);
                            }
                        }
                        Ok(None) => {}
                        Err(violation) => {
                            tracing::warn!("protocol violation: {violation}");
                            return End::Violation;
                        }
                    },
                    // tungstenite answers pings itself.
                    Message::Ping(_) | Message::Pong(_) => {}
                    Message::Binary(_) | Message::Frame(_) => {
                        tracing::warn!("protocol violation: {}", Violation::Frame);
                        return End::Violation;
                    }
                    Message::Close(_) => return End::Lost,
                }
            }
            Input::Frame(Some(Err(_)) | None) => return End::Lost,
        }
    }
}

/// Why one rejoin attempt failed.
enum AttemptError {
    /// Redialing cannot help (the seat is gone, or the server refuses us).
    Fatal(String),
    Retry(String),
}

impl From<ConnectError> for AttemptError {
    fn from(error: ConnectError) -> Self {
        match error {
            // A refusal of `hello` is deterministic: wrong passphrase, unsupported version.
            ConnectError::WrongPassphrase | ConnectError::Refused(_) => {
                AttemptError::Fatal(error.to_string())
            }
            other => AttemptError::Retry(other.to_string()),
        }
    }
}

/// One redial: connect, hello, `rejoin_room`, and wait for the snapshot.
async fn attempt(
    url: &str,
    passphrase: Option<&str>,
    seat: &Seat,
) -> Result<(Socket, RoomViewParts, String), AttemptError> {
    let mut socket = handshake(url, passphrase).await?;
    let rejoin = ClientMessage::RejoinRoom {
        request_id: REJOIN_REQUEST_ID,
        code: seat.code.clone(),
        member_id: seat.member_id,
        token: seat.token.clone(),
    };
    if !send(&mut socket, &rejoin).await {
        return Err(AttemptError::Retry("cannot send rejoin_room".to_owned()));
    }
    loop {
        match socket.next().await {
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            Some(Ok(Message::Text(text))) => {
                return match serde_json::from_str::<ServerMessage>(text.as_str()) {
                    Ok(ServerMessage::RoomJoined {
                        request_id: REJOIN_REQUEST_ID,
                        member_id,
                        room,
                        reconnect_token,
                    }) => match mapping::view_parts(member_id, &room) {
                        Ok(parts) => Ok((socket, parts, reconnect_token)),
                        Err(e) => Err(AttemptError::Retry(format!("bad snapshot: {e}"))),
                    },
                    Ok(ServerMessage::Error {
                        request_id: Some(REJOIN_REQUEST_ID),
                        code:
                            code @ (ErrorCode::CannotRejoin
                            | ErrorCode::RoomNotFound
                            | ErrorCode::WrongPassphrase
                            | ErrorCode::UnsupportedVersion),
                        ..
                    }) => Err(AttemptError::Fatal(format!("the server answered {code:?}"))),
                    Ok(ServerMessage::Error { code, .. }) => {
                        Err(AttemptError::Retry(format!("the server answered {code:?}")))
                    }
                    Ok(_) => Err(AttemptError::Retry(
                        "unexpected reply to rejoin_room".to_owned(),
                    )),
                    Err(e) => Err(AttemptError::Retry(format!("unparseable reply: {e}"))),
                };
            }
            Some(Ok(Message::Binary(_) | Message::Frame(_))) => {
                return Err(AttemptError::Retry("unexpected frame".to_owned()));
            }
            Some(Ok(Message::Close(_))) | None => {
                return Err(AttemptError::Retry("closed during rejoin".to_owned()));
            }
            Some(Err(e)) => return Err(AttemptError::Retry(e.to_string())),
        }
    }
}

enum Reconnect {
    Rejoined(Box<Socket>, Box<RoomViewParts>, String),
    /// Out of time, or a fatal reply.
    GaveUp,
    /// The user left while reconnecting.
    Left(oneshot::Sender<()>),
    /// The command channel closed.
    Dropped,
}

/// Redials with backoff until it rejoins, gives up, or the user leaves.
async fn reconnect(
    url: &str,
    passphrase: Option<&str>,
    seat: &Seat,
    timing: &Timing,
    commands: &mut mpsc::Receiver<Command>,
) -> Reconnect {
    let lost_at = Instant::now();
    let mut delay = timing.first_retry;
    loop {
        if lost_at.elapsed() >= timing.give_up_after {
            tracing::warn!("gave up reconnecting: out of time");
            return Reconnect::GaveUp;
        }
        let attempting = timeout(CONNECT_TIMEOUT, attempt(url, passphrase, seat));
        tokio::pin!(attempting);
        let result = loop {
            tokio::select! {
                result = &mut attempting => break result,
                command = commands.recv() => match command {
                    None => return Reconnect::Dropped,
                    Some(Command::Leave(done)) => return Reconnect::Left(done),
                    Some(Command::Request { .. }) => {
                        tracing::debug!("dropped a request while reconnecting");
                    }
                },
            }
        };
        match result {
            Ok(Ok((socket, parts, token))) => {
                return Reconnect::Rejoined(Box::new(socket), Box::new(parts), token);
            }
            Ok(Err(AttemptError::Fatal(reason))) => {
                tracing::warn!("gave up reconnecting: {reason}");
                return Reconnect::GaveUp;
            }
            Ok(Err(AttemptError::Retry(reason))) => {
                tracing::debug!("reconnect attempt failed: {reason}");
            }
            Err(_) => tracing::debug!("reconnect attempt failed: timed out"),
        }
        let backoff = sleep(delay);
        tokio::pin!(backoff);
        loop {
            tokio::select! {
                () = &mut backoff => break,
                command = commands.recv() => match command {
                    None => return Reconnect::Dropped,
                    Some(Command::Leave(done)) => return Reconnect::Left(done),
                    Some(Command::Request { .. }) => {
                        tracing::debug!("dropped a request while reconnecting");
                    }
                },
            }
        }
        delay = (delay * 2).min(timing.max_retry);
    }
}

pub(crate) async fn run(
    mut socket: Socket,
    mut commands: mpsc::Receiver<Command>,
    events: mpsc::Sender<ServerEvent>,
    url: String,
    passphrase: Option<String>,
    timing: Timing,
) {
    let mut wire = Wire::default();
    loop {
        let end = serve(&mut socket, &mut wire, &mut commands, &events, &timing).await;
        match end {
            End::Quiet(done) => {
                // Waiting create/join callers get Disconnected now.
                drop(wire);
                drop(commands);
                close(&mut socket).await;
                if let Some(done) = done {
                    let _ = done.send(());
                }
                return;
            }
            End::Lost if wire.seat.is_some() => {}
            End::Lost | End::Violation => {
                // Waiting create/join callers get Disconnected now, not after the event send below.
                drop(wire);
                // Later gateway calls fail with Disconnected before the event is seen.
                drop(commands);
                let _ = timeout(CLOSE_TIMEOUT, socket.close(None)).await;
                let _ = events.send(ServerEvent::Disconnected).await;
                return;
            }
        }
        // Lost while in a room: redial and rejoin.
        tracing::warn!("connection lost; reconnecting");
        wire.waiters.clear();
        let _ = timeout(CLOSE_TIMEOUT, socket.close(None)).await;
        if events.send(ServerEvent::ConnectionLost).await.is_err() {
            return;
        }
        let Some(seat) = wire.seat.as_ref() else {
            return; // unreachable: checked above
        };
        match reconnect(&url, passphrase.as_deref(), seat, &timing, &mut commands).await {
            Reconnect::Rejoined(new_socket, parts, token) => {
                tracing::info!("rejoined room {}", parts.code);
                wire.media.clone_from(&parts.media);
                wire.last_id = REJOIN_REQUEST_ID;
                if let Some(seat) = wire.seat.as_mut() {
                    seat.token = token;
                }
                socket = *new_socket;
                if events.send(ServerEvent::Rejoined(*parts)).await.is_err() {
                    close(&mut socket).await;
                    return;
                }
            }
            Reconnect::GaveUp => {
                drop(wire);
                drop(commands);
                let _ = events.send(ServerEvent::Disconnected).await;
                return;
            }
            Reconnect::Left(done) => {
                let _ = done.send(());
                return;
            }
            Reconnect::Dropped => return,
        }
    }
}
