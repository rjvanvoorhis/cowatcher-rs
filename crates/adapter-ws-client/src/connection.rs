//! The socket task: one task owns the whole stream, so tungstenite can answer
//! Ping frames while the task reads.

use crate::mapping::{self, MappingError, Outgoing};
use app::client::ports::{GatewayError, Rejection, ServerEvent};
use domain::ids::MemberId;
use domain::media::MediaItem;
use domain::room::Revision;
use domain::time::{LocalInstant, ServerInstant};
use domain::view::{RoomUpdate, RoomViewParts};
use futures_util::{SinkExt, StreamExt};
use protocol::{ClientMessage, ServerMessage};
use std::collections::HashMap;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;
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

/// Per-connection state: request ids, callers awaiting a snapshot, and the
/// room's media list (for the active item's duration).
#[derive(Default)]
struct Wire {
    last_id: u64,
    waiters: HashMap<u64, Waiter>,
    media: Vec<MediaItem>,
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

    fn inbound(&mut self, text: &str) -> Result<Option<ServerEvent>, Violation> {
        let message: ServerMessage = serde_json::from_str(text)?;
        let event = match message {
            ServerMessage::Welcome { .. } => return Err(Violation::LateWelcome),
            ServerMessage::RoomCreated {
                request_id,
                member_id,
                room,
                reconnect_token: _, // stored by plan 017
            }
            | ServerMessage::RoomJoined {
                request_id,
                member_id,
                room,
                reconnect_token: _, // stored by plan 017
            } => {
                let waiter = self
                    .waiters
                    .remove(&request_id)
                    .ok_or(Violation::UnknownRequest(request_id))?;
                let parts = mapping::view_parts(member_id, &room)?;
                self.media.clone_from(&parts.media);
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
}

enum End {
    Quiet(Option<oneshot::Sender<()>>),
    Lost,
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

pub(crate) async fn run(
    mut socket: Socket,
    mut commands: mpsc::Receiver<Command>,
    events: mpsc::Sender<ServerEvent>,
) {
    let mut wire = Wire::default();
    let end = loop {
        let input = tokio::select! {
            command = commands.recv() => Input::Command(command),
            frame = socket.next() => Input::Frame(frame),
        };
        match input {
            Input::Command(None) => break End::Quiet(None),
            Input::Command(Some(Command::Leave(done))) => {
                // Free the seat at once; a failed send just means it is already gone.
                let _ = send(&mut socket, &wire.outbound(Outgoing::Leave, None)).await;
                break End::Quiet(Some(done));
            }
            Input::Command(Some(Command::Request { outgoing, waiter })) => {
                let message = wire.outbound(outgoing, waiter);
                if !send(&mut socket, &message).await {
                    break End::Lost;
                }
            }
            Input::Frame(Some(Ok(Message::Text(text)))) => match wire.inbound(text.as_str()) {
                Ok(Some(event)) => {
                    if events.send(event).await.is_err() {
                        break End::Quiet(None);
                    }
                }
                Ok(None) => {}
                Err(violation) => {
                    tracing::warn!("protocol violation: {violation}");
                    break End::Lost;
                }
            },
            // tungstenite answers pings itself.
            Input::Frame(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
            Input::Frame(Some(Ok(Message::Binary(_) | Message::Frame(_)))) => {
                tracing::warn!("protocol violation: {}", Violation::Frame);
                break End::Lost;
            }
            Input::Frame(Some(Ok(Message::Close(_)) | Err(_)) | None) => break End::Lost,
        }
    };
    // Waiting create/join callers get Disconnected now, not after the event send below.
    drop(wire);
    // Later gateway calls fail with Disconnected before the event is seen.
    drop(commands);
    match end {
        End::Quiet(done) => {
            close(&mut socket).await;
            if let Some(done) = done {
                let _ = done.send(());
            }
        }
        End::Lost => {
            let _ = socket.close(None).await;
            let _ = events.send(ServerEvent::Disconnected).await;
        }
    }
}
