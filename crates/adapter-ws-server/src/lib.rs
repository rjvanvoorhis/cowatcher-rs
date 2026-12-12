//! Server-side WebSocket adapter. Drives the `app::server` use cases over one
//! route, `GET /ws`, speaking the `protocol` crate's JSON messages.

mod connection;
mod events;
mod mapping;

pub use events::{Broadcaster, EVENT_BUFFER};

use app::server::create_room::CreateRoom;
use app::server::join_room::JoinRoom;
use app::server::leave_room::LeaveRoom;
use app::server::ports::{IdGenerator, RoomRepository, ServerClock};
use app::server::select_media::SelectMedia;
use app::server::server_time::ServerTime;
use app::server::submit_intent::SubmitIntent;
use axum::Router;
use axum::extract::State;
use axum::extract::ws::WebSocketUpgrade;
use axum::response::Response;
use axum::routing::get;
use std::sync::Arc;

/// The use cases the connections drive.
pub struct Handlers<R, I, C> {
    pub create_room: CreateRoom<R, I, Arc<Broadcaster>>,
    pub join_room: JoinRoom<R, I, Arc<Broadcaster>>,
    pub leave_room: LeaveRoom<R, Arc<Broadcaster>>,
    pub select_media: SelectMedia<R, Arc<Broadcaster>>,
    pub submit_intent: SubmitIntent<R, C, Arc<Broadcaster>>,
    pub server_time: ServerTime<C>,
}

/// Builds the router with the `/ws` WebSocket route.
pub fn router<R, I, C>(handlers: Handlers<R, I, C>) -> Router
where
    R: RoomRepository + Send + Sync + 'static,
    I: IdGenerator + Send + Sync + 'static,
    C: ServerClock + Send + Sync + 'static,
{
    Router::new()
        .route("/ws", get(ws_handler::<R, I, C>))
        .with_state(Arc::new(handlers))
}

async fn ws_handler<R, I, C>(
    ws: WebSocketUpgrade,
    State(state): State<Arc<Handlers<R, I, C>>>,
) -> Response
where
    R: RoomRepository + Send + Sync + 'static,
    I: IdGenerator + Send + Sync + 'static,
    C: ServerClock + Send + Sync + 'static,
{
    ws.on_upgrade(move |socket| connection::run(socket, state))
}
