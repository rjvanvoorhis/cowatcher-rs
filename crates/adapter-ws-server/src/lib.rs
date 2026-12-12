//! Server-side WebSocket adapter. Drives the `app::server` use cases over one
//! route, `GET /ws`, speaking the `protocol` crate's JSON messages.

mod connection;
mod mapping;

use app::server::create_room::CreateRoom;
use app::server::leave_room::LeaveRoom;
use app::server::ports::{IdGenerator, RoomRepository};
use axum::Router;
use axum::extract::State;
use axum::extract::ws::WebSocketUpgrade;
use axum::response::Response;
use axum::routing::get;
use std::sync::Arc;

/// The use cases the connections drive.
pub struct Handlers<R, I> {
    pub create_room: CreateRoom<R, I>,
    pub leave_room: LeaveRoom<R>,
}

/// Builds the router with the `/ws` WebSocket route.
pub fn router<R, I>(handlers: Handlers<R, I>) -> Router
where
    R: RoomRepository + Send + Sync + 'static,
    I: IdGenerator + Send + Sync + 'static,
{
    Router::new()
        .route("/ws", get(ws_handler::<R, I>))
        .with_state(Arc::new(handlers))
}

async fn ws_handler<R, I>(
    ws: WebSocketUpgrade,
    State(state): State<Arc<Handlers<R, I>>>,
) -> Response
where
    R: RoomRepository + Send + Sync + 'static,
    I: IdGenerator + Send + Sync + 'static,
{
    ws.on_upgrade(move |socket| connection::run(socket, state))
}
