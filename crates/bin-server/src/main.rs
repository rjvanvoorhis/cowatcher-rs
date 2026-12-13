//! `cowatcher-server`: wires the room use cases to the WebSocket adapter and
//! serves it.

mod clock;
mod ids;

use adapter_ws_server::{Broadcaster, Handlers, Passphrase, Timing, router};
use anyhow::Context;
use app::server::add_media::AddMedia;
use app::server::create_room::CreateRoom;
use app::server::disconnect_member::DisconnectMember;
use app::server::expire_member::ExpireMember;
use app::server::join_room::JoinRoom;
use app::server::leave_room::LeaveRoom;
use app::server::rejoin_room::RejoinRoom;
use app::server::select_media::SelectMedia;
use app::server::send_chat::SendChat;
use app::server::server_time::ServerTime;
use app::server::submit_intent::SubmitIntent;
use app::testing::InMemoryRooms;
use clap::Parser;
use clock::MonotonicClock;
use ids::ServerIds;
use std::net::SocketAddr;
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
struct Args {
    /// Address to listen on.
    #[arg(long, env = "COWATCHER_BIND", default_value = "127.0.0.1:7878")]
    bind: SocketAddr,
    /// Passphrase clients must send to connect. Prefer the environment
    /// variable (a flag shows up in `ps`). Unset: anyone who can reach the
    /// server can use it.
    #[arg(long, env = "COWATCHER_PASSPHRASE", hide_env_values = true)]
    passphrase: Option<String>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();
    let args = Args::parse();
    let passphrase = args
        .passphrase
        .map(Passphrase::new)
        .transpose()
        .context("invalid COWATCHER_PASSPHRASE / --passphrase")?;
    if passphrase.is_none() {
        tracing::warn!(
            "no passphrase set (COWATCHER_PASSPHRASE): anyone who can reach this server can use it"
        );
    }

    // Rooms are ephemeral: the in-memory store is the production store.
    let rooms = Arc::new(InMemoryRooms::new());
    let ids = Arc::new(ServerIds::new());
    let events = Arc::new(Broadcaster::new());
    // One clock for every reading, so pongs and playback anchors share an origin.
    let clock = Arc::new(MonotonicClock::new());
    let handlers = Handlers {
        create_room: CreateRoom::new(rooms.clone(), ids.clone(), events.clone()),
        join_room: JoinRoom::new(rooms.clone(), ids, events.clone()),
        leave_room: LeaveRoom::new(rooms.clone(), events.clone()),
        disconnect_member: DisconnectMember::new(rooms.clone(), clock.clone(), events.clone()),
        rejoin_room: RejoinRoom::new(rooms.clone(), events.clone()),
        expire_member: ExpireMember::new(rooms.clone(), clock.clone(), events.clone()),
        add_media: AddMedia::new(rooms.clone(), events.clone()),
        select_media: SelectMedia::new(rooms.clone(), events.clone()),
        submit_intent: SubmitIntent::new(rooms.clone(), clock.clone(), events.clone()),
        send_chat: SendChat::new(rooms, clock.clone(), events),
        server_time: ServerTime::new(clock),
    };

    let listener = tokio::net::TcpListener::bind(args.bind)
        .await
        .with_context(|| format!("binding {}", args.bind))?;
    tracing::info!("listening on ws://{}/ws", listener.local_addr()?);
    axum::serve(listener, router(handlers, passphrase, Timing::default()))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
