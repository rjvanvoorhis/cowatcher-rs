//! One WebSocket connection: a small state machine over `protocol` messages.

use crate::mapping::{media_from_dto, snapshot};
use crate::passphrase::Passphrase;
use crate::{EVENT_BUFFER, Handlers, Shared};
use app::server::add_media::AddMediaError;
use app::server::create_room::{CreateRoomError, CreateRoomRequest};
use app::server::join_room::{JoinRoomError, JoinRoomRequest};
use app::server::ports::{IdGenerator, RepositoryError, RoomRepository, ServerClock};
use app::server::rejoin_room::{RejoinRoomError, RejoinRoomRequest};
use app::server::select_media::SelectMediaError;
use app::server::send_chat::SendChatError;
use app::server::submit_intent::SubmitIntentError;
use axum::extract::ws::{Message, WebSocket};
use domain::chat::ChatText;
use domain::ids::{LinkId, MemberId, ReconnectToken, RoomCode};
use domain::media::MediaFingerprint;
use domain::member::DisplayName;
use domain::playback::PlaybackIntent;
use domain::room::{Departure, Disconnect, Expiry, Revision, RoomError};
use domain::time::Millis;
use protocol::{ClientMessage, ErrorCode, MediaItemDto, PROTOCOL_VERSION, ServerMessage};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::mpsc;
use tokio::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
enum ConnState {
    AwaitingHello,
    Ready,
    InRoom { code: RoomCode, member: MemberId },
}

/// What to do after handling one inbound message.
struct Step {
    reply: ServerMessage,
    next: ConnState,
    close: bool,
}

impl Step {
    fn reply(reply: ServerMessage, next: ConnState) -> Self {
        Step {
            reply,
            next,
            close: false,
        }
    }
}

fn error(request_id: Option<u64>, code: ErrorCode, message: impl Into<String>) -> ServerMessage {
    ServerMessage::Error {
        request_id,
        code,
        message: message.into(),
    }
}

/// The outcome of looking at a message in the current state.
enum Decision<'a> {
    /// Answer without running a use case.
    Reply(Box<Step>),
    /// Run the create-room use case with these fields.
    Create {
        request_id: u64,
        display_name: &'a str,
    },
    /// Run the join-room use case with these fields.
    Join {
        request_id: u64,
        code: &'a str,
        display_name: &'a str,
    },
    /// Run the rejoin-room use case with these fields.
    Rejoin {
        request_id: u64,
        code: &'a str,
        member_id: u64,
        token: &'a str,
    },
    /// Run the leave-room use case.
    Leave {
        request_id: u64,
        code: RoomCode,
        member: MemberId,
    },
    /// Run the add-media use case.
    Add {
        request_id: u64,
        code: RoomCode,
        member: MemberId,
        item: &'a MediaItemDto,
    },
    /// Run the select-media use case.
    Select {
        request_id: u64,
        code: RoomCode,
        member: MemberId,
        fingerprint: Option<&'a str>,
    },
    /// Answer a time-sync ping with the server clock.
    Ping {
        request_id: u64,
        client_sent_ms: u64,
    },
    /// Run the send-chat use case.
    Chat {
        request_id: u64,
        code: RoomCode,
        member: MemberId,
        text: &'a str,
    },
    /// Run the submit-intent use case.
    Intent {
        request_id: u64,
        code: RoomCode,
        member: MemberId,
        intent: PlaybackIntent,
    },
}

impl Decision<'_> {
    /// An answer without running a use case.
    fn reply(step: Step) -> Self {
        Decision::Reply(Box::new(step))
    }
}

/// Decides what to do with a message: reply directly, or run a use case.
fn decide<'a>(
    state: &ConnState,
    passphrase: Option<&Passphrase>,
    message: &'a ClientMessage,
) -> Decision<'a> {
    match state {
        ConnState::AwaitingHello => decide_awaiting_hello(passphrase, message),
        ConnState::Ready => decide_ready(message),
        ConnState::InRoom { code, member } => decide_in_room(code, *member, message),
    }
}

/// The decision for a message before `hello`.
fn decide_awaiting_hello<'a>(
    required: Option<&Passphrase>,
    message: &'a ClientMessage,
) -> Decision<'a> {
    let stay = ConnState::AwaitingHello;
    Decision::reply(match message {
        ClientMessage::Hello {
            protocol_version, ..
        } if *protocol_version != PROTOCOL_VERSION => Step {
            reply: error(
                None,
                ErrorCode::UnsupportedVersion,
                format!(
                    "server speaks protocol {PROTOCOL_VERSION}, client sent {protocol_version}"
                ),
            ),
            next: stay,
            close: true,
        },
        ClientMessage::Hello {
            passphrase: given, ..
        } if !required.is_none_or(|p| p.admits(given.as_deref())) => {
            tracing::info!("refused a connection: wrong or missing passphrase");
            Step {
                reply: error(
                    None,
                    ErrorCode::WrongPassphrase,
                    "wrong or missing passphrase",
                ),
                next: stay,
                close: true,
            }
        }
        ClientMessage::Hello { .. } => Step::reply(
            ServerMessage::Welcome {
                protocol_version: PROTOCOL_VERSION,
            },
            ConnState::Ready,
        ),
        ClientMessage::CreateRoom { request_id, .. }
        | ClientMessage::JoinRoom { request_id, .. }
        | ClientMessage::AddMedia { request_id, .. }
        | ClientMessage::SelectMedia { request_id, .. }
        | ClientMessage::Play { request_id }
        | ClientMessage::Pause { request_id }
        | ClientMessage::Seek { request_id, .. }
        | ClientMessage::SendChat { request_id, .. }
        | ClientMessage::RejoinRoom { request_id, .. }
        | ClientMessage::LeaveRoom { request_id }
        | ClientMessage::TimePing { request_id, .. } => Step::reply(
            error(
                Some(*request_id),
                ErrorCode::HelloRequired,
                "send hello first",
            ),
            stay,
        ),
    })
}

/// The decision for a message from a connection that said hello but is not in
/// a room.
fn decide_ready(message: &ClientMessage) -> Decision<'_> {
    let stay = ConnState::Ready;
    match message {
        ClientMessage::Hello { .. } => Decision::reply(Step::reply(
            error(None, ErrorCode::InvalidRequest, "hello already received"),
            stay,
        )),
        ClientMessage::AddMedia { request_id, .. }
        | ClientMessage::SelectMedia { request_id, .. }
        | ClientMessage::Play { request_id }
        | ClientMessage::Pause { request_id }
        | ClientMessage::Seek { request_id, .. }
        | ClientMessage::SendChat { request_id, .. }
        | ClientMessage::LeaveRoom { request_id } => Decision::reply(Step::reply(
            error(
                Some(*request_id),
                ErrorCode::NotInRoom,
                "join or create a room first",
            ),
            stay,
        )),
        ClientMessage::TimePing {
            request_id,
            client_sent_ms,
        } => Decision::Ping {
            request_id: *request_id,
            client_sent_ms: *client_sent_ms,
        },
        ClientMessage::JoinRoom {
            request_id,
            code,
            display_name,
        } => Decision::Join {
            request_id: *request_id,
            code: code.as_str(),
            display_name: display_name.as_str(),
        },
        ClientMessage::RejoinRoom {
            request_id,
            code,
            member_id,
            token,
        } => Decision::Rejoin {
            request_id: *request_id,
            code: code.as_str(),
            member_id: *member_id,
            token: token.as_str(),
        },
        ClientMessage::CreateRoom {
            request_id,
            display_name,
        } => Decision::Create {
            request_id: *request_id,
            display_name: display_name.as_str(),
        },
    }
}

/// The decision for a message from a member who is in a room.
fn decide_in_room<'a>(
    code: &RoomCode,
    member: MemberId,
    message: &'a ClientMessage,
) -> Decision<'a> {
    let stay = ConnState::InRoom {
        code: code.clone(),
        member,
    };
    let intent = |request_id: &u64, intent| Decision::Intent {
        request_id: *request_id,
        code: code.clone(),
        member,
        intent,
    };
    match message {
        ClientMessage::Hello { .. } => Decision::reply(Step::reply(
            error(None, ErrorCode::InvalidRequest, "hello already received"),
            stay,
        )),
        ClientMessage::CreateRoom { request_id, .. }
        | ClientMessage::JoinRoom { request_id, .. }
        | ClientMessage::RejoinRoom { request_id, .. } => Decision::reply(Step::reply(
            error(
                Some(*request_id),
                ErrorCode::AlreadyInRoom,
                "leave the current room first",
            ),
            stay,
        )),
        ClientMessage::LeaveRoom { request_id } => Decision::Leave {
            request_id: *request_id,
            code: code.clone(),
            member,
        },
        ClientMessage::AddMedia { request_id, item } => Decision::Add {
            request_id: *request_id,
            code: code.clone(),
            member,
            item,
        },
        ClientMessage::SelectMedia {
            request_id,
            fingerprint,
        } => Decision::Select {
            request_id: *request_id,
            code: code.clone(),
            member,
            fingerprint: fingerprint.as_deref(),
        },
        ClientMessage::SendChat { request_id, text } => Decision::Chat {
            request_id: *request_id,
            code: code.clone(),
            member,
            text: text.as_str(),
        },
        ClientMessage::Play { request_id } => intent(request_id, PlaybackIntent::Play),
        ClientMessage::Pause { request_id } => intent(request_id, PlaybackIntent::Pause),
        ClientMessage::Seek {
            request_id,
            position_ms,
        } => intent(request_id, PlaybackIntent::Seek(Millis(*position_ms))),
        ClientMessage::TimePing {
            request_id,
            client_sent_ms,
        } => Decision::Ping {
            request_id: *request_id,
            client_sent_ms: *client_sent_ms,
        },
    }
}

fn parse_create(display_name: &str) -> Result<CreateRoomRequest, String> {
    let host_name = DisplayName::parse(display_name).map_err(|e| e.to_string())?;
    Ok(CreateRoomRequest { host_name })
}

async fn create<R, I, C>(
    handlers: &Handlers<R, I, C>,
    request_id: u64,
    display_name: &str,
    link: LinkId,
    tx: mpsc::Sender<ServerMessage>,
) -> Step
where
    R: RoomRepository + Send + Sync,
    I: IdGenerator + Send + Sync,
    C: ServerClock + Send + Sync,
{
    let request = match parse_create(display_name) {
        Ok(request) => request,
        Err(message) => {
            return Step::reply(
                error(Some(request_id), ErrorCode::InvalidRequest, message),
                ConnState::Ready,
            );
        }
    };
    match handlers.create_room.execute(request, link, tx).await {
        Ok(created) => Step::reply(
            ServerMessage::RoomCreated {
                request_id,
                member_id: created.host.0,
                room: snapshot(&created.room),
                reconnect_token: created.token.as_str().to_owned(),
            },
            ConnState::InRoom {
                code: created.room.code().clone(),
                member: created.host,
            },
        ),
        Err(e @ (CreateRoomError::NoFreeCode { .. } | CreateRoomError::Repository(_))) => {
            tracing::error!("create_room failed: {e}");
            Step::reply(
                error(
                    Some(request_id),
                    ErrorCode::Internal,
                    "could not create room",
                ),
                ConnState::Ready,
            )
        }
    }
}

async fn join<R, I, C>(
    handlers: &Handlers<R, I, C>,
    request_id: u64,
    code: &str,
    display_name: &str,
    link: LinkId,
    tx: mpsc::Sender<ServerMessage>,
) -> Step
where
    R: RoomRepository + Send + Sync,
    I: IdGenerator + Send + Sync,
    C: ServerClock + Send + Sync,
{
    let parsed = RoomCode::parse(code)
        .map_err(|e| e.to_string())
        .and_then(|code| {
            DisplayName::parse(display_name)
                .map(|name| JoinRoomRequest { code, name })
                .map_err(|e| e.to_string())
        });
    let request = match parsed {
        Ok(request) => request,
        Err(message) => {
            return Step::reply(
                error(Some(request_id), ErrorCode::InvalidRequest, message),
                ConnState::Ready,
            );
        }
    };
    match handlers.join_room.execute(request, link, tx).await {
        Ok(joined) => Step::reply(
            ServerMessage::RoomJoined {
                request_id,
                member_id: joined.member.0,
                room: snapshot(&joined.room),
                reconnect_token: joined.token.as_str().to_owned(),
            },
            ConnState::InRoom {
                code: joined.room.code().clone(),
                member: joined.member,
            },
        ),
        Err(JoinRoomError::Repository(RepositoryError::NotFound(code))) => Step::reply(
            error(
                Some(request_id),
                ErrorCode::RoomNotFound,
                format!("no room with code {code}"),
            ),
            ConnState::Ready,
        ),
        Err(JoinRoomError::Room(e @ RoomError::RoomFull { .. })) => Step::reply(
            error(Some(request_id), ErrorCode::RoomFull, e.to_string()),
            ConnState::Ready,
        ),
        Err(e) => {
            tracing::error!("join_room failed: {e}");
            Step::reply(
                error(Some(request_id), ErrorCode::Internal, "could not join room"),
                ConnState::Ready,
            )
        }
    }
}

async fn rejoin<R, I, C>(
    handlers: &Handlers<R, I, C>,
    request_id: u64,
    code: &str,
    member_id: u64,
    token: &str,
    link: LinkId,
    tx: mpsc::Sender<ServerMessage>,
) -> Step
where
    R: RoomRepository + Send + Sync,
    I: IdGenerator + Send + Sync,
    C: ServerClock + Send + Sync,
{
    let parsed = RoomCode::parse(code)
        .map_err(|e| e.to_string())
        .and_then(|code| {
            ReconnectToken::parse(token)
                .map(|token| RejoinRoomRequest {
                    code,
                    member: MemberId(member_id),
                    token,
                })
                .map_err(|e| e.to_string())
        });
    let request = match parsed {
        Ok(request) => request,
        Err(message) => {
            return Step::reply(
                error(Some(request_id), ErrorCode::InvalidRequest, message),
                ConnState::Ready,
            );
        }
    };
    let token = request.token.clone();
    match handlers.rejoin_room.execute(request, link, tx).await {
        Ok(room) => Step::reply(
            ServerMessage::RoomJoined {
                request_id,
                member_id,
                room: snapshot(&room),
                reconnect_token: token.as_str().to_owned(),
            },
            ConnState::InRoom {
                code: room.code().clone(),
                member: MemberId(member_id),
            },
        ),
        Err(RejoinRoomError::Repository(RepositoryError::NotFound(code))) => Step::reply(
            error(
                Some(request_id),
                ErrorCode::RoomNotFound,
                format!("no room with code {code}"),
            ),
            ConnState::Ready,
        ),
        Err(RejoinRoomError::Room(RoomError::NotAMember(_) | RoomError::WrongToken(_))) => {
            Step::reply(
                error(
                    Some(request_id),
                    ErrorCode::CannotRejoin,
                    "that seat is gone or the token is wrong",
                ),
                ConnState::Ready,
            )
        }
        Err(e) => {
            tracing::error!("rejoin_room failed: {e}");
            Step::reply(
                error(
                    Some(request_id),
                    ErrorCode::Internal,
                    "could not rejoin room",
                ),
                ConnState::Ready,
            )
        }
    }
}

async fn leave<R, I, C>(
    handlers: &Handlers<R, I, C>,
    request_id: u64,
    code: &RoomCode,
    member: MemberId,
    state: &ConnState,
) -> Step
where
    R: RoomRepository + Send + Sync,
    I: IdGenerator + Send + Sync,
    C: ServerClock + Send + Sync,
{
    match handlers.leave_room.execute(code, member).await {
        Ok(departure) => {
            if departure == Departure::LastMember {
                tracing::info!("room {code} closed");
            }
            Step::reply(ServerMessage::Left { request_id }, ConnState::Ready)
        }
        Err(e) => {
            tracing::warn!("leaving room {code} failed: {e}");
            Step::reply(
                error(
                    Some(request_id),
                    ErrorCode::Internal,
                    "could not leave room",
                ),
                state.clone(),
            )
        }
    }
}

/// Maps a use case's room-level outcome to the reply to the requester.
fn playback_reply(request_id: u64, outcome: Result<Revision, RoomOutcomeError>) -> ServerMessage {
    match outcome {
        Ok(revision) => ServerMessage::Accepted {
            request_id,
            revision: revision.0,
        },
        Err(RoomOutcomeError::Room(e @ RoomError::NotHost(_))) => {
            error(Some(request_id), ErrorCode::NotHost, e.to_string())
        }
        Err(RoomOutcomeError::Room(e @ RoomError::NoActiveMedia)) => {
            error(Some(request_id), ErrorCode::NoActiveMedia, e.to_string())
        }
        Err(RoomOutcomeError::Room(
            e @ (RoomError::UnknownMedia(_)
            | RoomError::Playback(_)
            | RoomError::DuplicateMedia(_)
            | RoomError::TooManyMedia { .. }),
        )) => error(Some(request_id), ErrorCode::InvalidRequest, e.to_string()),
        Err(e) => {
            tracing::error!("playback request failed: {e}");
            error(Some(request_id), ErrorCode::Internal, "request failed")
        }
    }
}

/// The two use-case errors share one shape; this lets one function map both.
#[derive(Debug)]
enum RoomOutcomeError {
    Room(RoomError),
    Repository(RepositoryError),
}

impl std::fmt::Display for RoomOutcomeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RoomOutcomeError::Room(e) => e.fmt(f),
            RoomOutcomeError::Repository(e) => e.fmt(f),
        }
    }
}

impl From<AddMediaError> for RoomOutcomeError {
    fn from(e: AddMediaError) -> Self {
        match e {
            AddMediaError::Room(e) => RoomOutcomeError::Room(e),
            AddMediaError::Repository(e) => RoomOutcomeError::Repository(e),
        }
    }
}

impl From<SelectMediaError> for RoomOutcomeError {
    fn from(e: SelectMediaError) -> Self {
        match e {
            SelectMediaError::Room(e) => RoomOutcomeError::Room(e),
            SelectMediaError::Repository(e) => RoomOutcomeError::Repository(e),
        }
    }
}

impl From<SubmitIntentError> for RoomOutcomeError {
    fn from(e: SubmitIntentError) -> Self {
        match e {
            SubmitIntentError::Room(e) => RoomOutcomeError::Room(e),
            SubmitIntentError::Repository(e) => RoomOutcomeError::Repository(e),
        }
    }
}

impl From<SendChatError> for RoomOutcomeError {
    fn from(e: SendChatError) -> Self {
        match e {
            SendChatError::Room(e) => RoomOutcomeError::Room(e),
            SendChatError::Repository(e) => RoomOutcomeError::Repository(e),
        }
    }
}

async fn add<R, I, C>(
    handlers: &Handlers<R, I, C>,
    request_id: u64,
    code: &RoomCode,
    member: MemberId,
    item: &MediaItemDto,
) -> ServerMessage
where
    R: RoomRepository + Send + Sync,
    C: ServerClock + Send + Sync,
{
    let item = match media_from_dto(item) {
        Ok(item) => item,
        Err(e) => return error(Some(request_id), ErrorCode::InvalidRequest, e.to_string()),
    };
    let outcome = handlers
        .add_media
        .execute(code, member, item)
        .await
        .map_err(RoomOutcomeError::from);
    playback_reply(request_id, outcome)
}

async fn select<R, I, C>(
    handlers: &Handlers<R, I, C>,
    request_id: u64,
    code: &RoomCode,
    member: MemberId,
    fingerprint: Option<&str>,
) -> ServerMessage
where
    R: RoomRepository + Send + Sync,
    C: ServerClock + Send + Sync,
{
    let fingerprint = match fingerprint.map(MediaFingerprint::parse).transpose() {
        Ok(fingerprint) => fingerprint,
        Err(e) => return error(Some(request_id), ErrorCode::InvalidRequest, e.to_string()),
    };
    let outcome = handlers
        .select_media
        .execute(code, member, fingerprint)
        .await
        .map_err(RoomOutcomeError::from);
    playback_reply(request_id, outcome)
}

async fn chat<R, I, C>(
    handlers: &Handlers<R, I, C>,
    request_id: u64,
    code: &RoomCode,
    member: MemberId,
    text: &str,
) -> ServerMessage
where
    R: RoomRepository + Send + Sync,
    C: ServerClock + Send + Sync,
{
    let text = match ChatText::parse(text) {
        Ok(text) => text,
        Err(e) => return error(Some(request_id), ErrorCode::InvalidRequest, e.to_string()),
    };
    let outcome = handlers
        .send_chat
        .execute(code, member, text)
        .await
        .map_err(RoomOutcomeError::from);
    playback_reply(request_id, outcome)
}

async fn intent<R, I, C>(
    handlers: &Handlers<R, I, C>,
    request_id: u64,
    code: &RoomCode,
    member: MemberId,
    intent: PlaybackIntent,
) -> ServerMessage
where
    R: RoomRepository + Send + Sync,
    C: ServerClock + Send + Sync,
{
    let outcome = handlers
        .submit_intent
        .execute(code, member, intent)
        .await
        .map_err(RoomOutcomeError::from);
    playback_reply(request_id, outcome)
}

/// Runs the use case a parsed message calls for and builds the step to take.
async fn handle_message<R, I, C>(
    handlers: &Handlers<R, I, C>,
    passphrase: Option<&Passphrase>,
    state: &ConnState,
    link: LinkId,
    events: &mut Option<mpsc::Receiver<ServerMessage>>,
    message: &ClientMessage,
) -> Step
where
    R: RoomRepository + Send + Sync,
    I: IdGenerator + Send + Sync,
    C: ServerClock + Send + Sync,
{
    match decide(state, passphrase, message) {
        Decision::Reply(step) => *step,
        Decision::Ping {
            request_id,
            client_sent_ms,
        } => Step::reply(
            ServerMessage::TimePong {
                request_id,
                client_sent_ms,
                server_ms: handlers.server_time.execute().0,
            },
            state.clone(),
        ),
        Decision::Create {
            request_id,
            display_name,
        } => {
            let (tx, rx) = mpsc::channel(EVENT_BUFFER);
            let step = create(handlers, request_id, display_name, link, tx).await;
            if matches!(step.next, ConnState::InRoom { .. }) {
                *events = Some(rx);
            }
            step
        }
        Decision::Join {
            request_id,
            code,
            display_name,
        } => {
            let (tx, rx) = mpsc::channel(EVENT_BUFFER);
            let step = join(handlers, request_id, code, display_name, link, tx).await;
            if matches!(step.next, ConnState::InRoom { .. }) {
                *events = Some(rx);
            }
            step
        }
        Decision::Rejoin {
            request_id,
            code,
            member_id,
            token,
        } => {
            let (tx, rx) = mpsc::channel(EVENT_BUFFER);
            let step = rejoin(handlers, request_id, code, member_id, token, link, tx).await;
            if matches!(step.next, ConnState::InRoom { .. }) {
                *events = Some(rx);
            }
            step
        }
        Decision::Leave {
            request_id,
            code,
            member,
        } => {
            let step = leave(handlers, request_id, &code, member, state).await;
            if matches!(step.next, ConnState::Ready) {
                *events = None;
            }
            step
        }
        Decision::Add {
            request_id,
            code,
            member,
            item,
        } => {
            let reply = add(handlers, request_id, &code, member, item).await;
            Step::reply(reply, state.clone())
        }
        Decision::Select {
            request_id,
            code,
            member,
            fingerprint,
        } => {
            let reply = select(handlers, request_id, &code, member, fingerprint).await;
            Step::reply(reply, state.clone())
        }
        Decision::Chat {
            request_id,
            code,
            member,
            text,
        } => {
            let reply = chat(handlers, request_id, &code, member, text).await;
            Step::reply(reply, state.clone())
        }
        Decision::Intent {
            request_id,
            code,
            member,
            intent: playback_intent,
        } => {
            let reply = intent(handlers, request_id, &code, member, playback_intent).await;
            Step::reply(reply, state.clone())
        }
    }
}

/// What `run` woke up for.
enum Input {
    Frame(Option<Result<Message, axum::Error>>),
    Event(Option<ServerMessage>),
}

async fn next_event(events: &mut Option<mpsc::Receiver<ServerMessage>>) -> Option<ServerMessage> {
    match events {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

/// Sends `message` as a JSON text frame; `false` means the connection is done.
async fn send(socket: &mut WebSocket, message: &ServerMessage) -> bool {
    match serde_json::to_string(message) {
        Ok(json) => socket.send(Message::Text(json.into())).await.is_ok(),
        Err(_) => false,
    }
}

/// Mints a [`LinkId`] per connection.
static NEXT_LINK: AtomicU64 = AtomicU64::new(0);

pub async fn run<R, I, C>(mut socket: WebSocket, shared: Arc<Shared<R, I, C>>)
where
    R: RoomRepository + Send + Sync + 'static,
    I: IdGenerator + Send + Sync + 'static,
    C: ServerClock + Send + Sync + 'static,
{
    let link = LinkId(NEXT_LINK.fetch_add(1, Ordering::Relaxed) + 1);
    let mut state = ConnState::AwaitingHello;
    let mut events: Option<mpsc::Receiver<ServerMessage>> = None;
    let mut last_inbound = Instant::now();
    loop {
        let input = tokio::select! {
            frame = socket.recv() => Input::Frame(frame),
            event = next_event(&mut events) => Input::Event(event),
            () = tokio::time::sleep_until(last_inbound + shared.timing.idle_timeout) => {
                tracing::info!("idle; dropping");
                break;
            }
        };
        let frame = match input {
            Input::Event(Some(message)) => {
                if !send(&mut socket, &message).await {
                    break;
                }
                continue;
            }
            Input::Event(None) => {
                tracing::warn!(
                    "event channel closed (fell behind, or a rejoin took over); closing"
                );
                break;
            }
            Input::Frame(Some(Ok(frame))) => {
                last_inbound = Instant::now();
                frame
            }
            Input::Frame(_) => break,
        };
        let step = match frame {
            Message::Close(_) => break,
            Message::Ping(_) | Message::Pong(_) => continue,
            Message::Binary(_) => Step::reply(
                error(
                    None,
                    ErrorCode::MalformedMessage,
                    "binary frames are not supported",
                ),
                state.clone(),
            ),
            Message::Text(text) => match serde_json::from_str::<ClientMessage>(text.as_str()) {
                Err(e) => Step::reply(
                    error(None, ErrorCode::MalformedMessage, e.to_string()),
                    state.clone(),
                ),
                Ok(message) => {
                    handle_message(
                        &shared.handlers,
                        shared.passphrase.as_ref(),
                        &state,
                        link,
                        &mut events,
                        &message,
                    )
                    .await
                }
            },
        };
        state = step.next;
        if !send(&mut socket, &step.reply).await {
            break;
        }
        if step.close {
            let _ = socket.send(Message::Close(None)).await;
            break;
        }
    }

    if let ConnState::InRoom { code, member } = state {
        drop_member(&shared, code, member, link).await;
    }
}

/// A connection ended while in a room: disconnect the member, keeping the
/// seat, and start the timer that expires it if they never come back.
async fn drop_member<R, I, C>(
    shared: &Arc<Shared<R, I, C>>,
    code: RoomCode,
    member: MemberId,
    link: LinkId,
) where
    R: RoomRepository + Send + Sync + 'static,
    I: IdGenerator + Send + Sync + 'static,
    C: ServerClock + Send + Sync + 'static,
{
    match shared
        .handlers
        .disconnect_member
        .execute(&code, member, link)
        .await
    {
        Ok(Disconnect::Disconnected { .. }) => {
            tracing::info!("member {member} dropped from room {code}; holding the seat");
            let shared = Arc::clone(shared);
            tokio::spawn(async move {
                tokio::time::sleep(shared.timing.expiry_delay).await;
                match shared.handlers.expire_member.execute(&code, member).await {
                    Ok(Expiry::Removed(Departure::LastMember)) => {
                        tracing::info!("room {code} closed");
                    }
                    Ok(Expiry::Removed(_)) => {
                        tracing::info!("member {member} did not come back to room {code}");
                    }
                    Ok(Expiry::NotDue) => {}
                    // The member left, or the room closed, in the meantime.
                    Err(e) => {
                        tracing::debug!("expiring member {member} in room {code}: {e}");
                    }
                }
            });
        }
        Ok(Disconnect::Stale) => {}
        Err(e) => tracing::warn!("disconnecting member {member} from room {code} failed: {e}"),
    }
}
