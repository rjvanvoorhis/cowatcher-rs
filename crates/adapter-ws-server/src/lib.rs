//! Server-side WebSocket adapter. Drives the `app::server` use cases over one
//! route, `GET /ws`, speaking the `protocol` crate's JSON messages.

mod connection;
mod events;
mod mapping;
mod passphrase;

pub use events::{Broadcaster, EVENT_BUFFER};
pub use passphrase::{BlankPassphrase, Passphrase};

use app::server::add_media::AddMedia;
use app::server::create_room::CreateRoom;
use app::server::disconnect_member::DisconnectMember;
use app::server::expire_member::ExpireMember;
use app::server::join_room::JoinRoom;
use app::server::leave_room::LeaveRoom;
use app::server::ports::{IdGenerator, RoomRepository, ServerClock};
use app::server::rejoin_room::RejoinRoom;
use app::server::select_media::SelectMedia;
use app::server::send_chat::SendChat;
use app::server::server_time::ServerTime;
use app::server::submit_intent::SubmitIntent;
use axum::Router;
use axum::extract::State;
use axum::extract::ws::WebSocketUpgrade;
use axum::response::Response;
use axum::routing::get;
use domain::room::RECONNECT_GRACE;
use std::sync::Arc;
use std::time::Duration;

/// How long a connection may go without any inbound frame before it is
/// treated as dropped: three of the client's 10 s `time_ping`s. Any inbound
/// frame, including WebSocket ping and pong, resets it.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// Connection and seat timing. `Default` is production.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// No inbound frame for this long: the connection is treated as dropped.
    pub idle_timeout: Duration,
    /// After a drop, when to try expiring the seat. Must be at least `RECONNECT_GRACE`.
    pub expiry_delay: Duration,
}

impl Default for Timing {
    /// 30 s idle timeout; the seat expires one second after the grace period
    /// (the slack keeps the domain's `now - since >= grace` check true when
    /// the timer fires, since tokio's timer and the server clock differ).
    fn default() -> Self {
        Timing {
            idle_timeout: IDLE_TIMEOUT,
            expiry_delay: Duration::from_millis(RECONNECT_GRACE.0) + Duration::from_secs(1),
        }
    }
}

/// The use cases the connections drive.
pub struct Handlers<R, I, C> {
    pub create_room: CreateRoom<R, I, Arc<Broadcaster>>,
    pub join_room: JoinRoom<R, I, Arc<Broadcaster>>,
    pub leave_room: LeaveRoom<R, Arc<Broadcaster>>,
    pub disconnect_member: DisconnectMember<R, C, Arc<Broadcaster>>,
    pub rejoin_room: RejoinRoom<R, Arc<Broadcaster>>,
    pub expire_member: ExpireMember<R, C, Arc<Broadcaster>>,
    pub add_media: AddMedia<R, Arc<Broadcaster>>,
    pub select_media: SelectMedia<R, Arc<Broadcaster>>,
    pub submit_intent: SubmitIntent<R, C, Arc<Broadcaster>>,
    pub send_chat: SendChat<R, C, Arc<Broadcaster>>,
    pub server_time: ServerTime<C>,
}

/// What every connection shares: the use cases, the passphrase, if any, and
/// the timing.
pub(crate) struct Shared<R, I, C> {
    pub(crate) handlers: Handlers<R, I, C>,
    pub(crate) passphrase: Option<Passphrase>,
    pub(crate) timing: Timing,
}

/// Builds the router with the `/ws` WebSocket route.
///
/// With `Some` passphrase, every `hello` must carry it or the connection gets
/// `wrong_passphrase` and is closed. `None` admits everyone.
pub fn router<R, I, C>(
    handlers: Handlers<R, I, C>,
    passphrase: Option<Passphrase>,
    timing: Timing,
) -> Router
where
    R: RoomRepository + Send + Sync + 'static,
    I: IdGenerator + Send + Sync + 'static,
    C: ServerClock + Send + Sync + 'static,
{
    Router::new()
        .route("/ws", get(ws_handler::<R, I, C>))
        .with_state(Arc::new(Shared {
            handlers,
            passphrase,
            timing,
        }))
}

async fn ws_handler<R, I, C>(
    ws: WebSocketUpgrade,
    State(state): State<Arc<Shared<R, I, C>>>,
) -> Response
where
    R: RoomRepository + Send + Sync + 'static,
    I: IdGenerator + Send + Sync + 'static,
    C: ServerClock + Send + Sync + 'static,
{
    ws.on_upgrade(move |socket| connection::run(socket, state))
}
