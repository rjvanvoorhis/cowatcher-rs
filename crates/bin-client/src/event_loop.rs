//! Feeds the session its inputs (server events, player events, a timer
//! tick) until the player closes, the user interrupts, or the session fails.

use app::client::ports::{LocalClock, MediaPlayer, PlayerError, ServerEvent, SessionGateway};
use app::client::session::{ClientInput, ClientSession, Notice, SessionError};
use domain::chat::{ChatError, ChatMessage, ChatText};
use domain::echo::PlayerEvent;
use std::future::Future;
use std::pin::pin;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{MissedTickBehavior, interval};

/// How a session ended without an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// The mpv window was closed (or mpv exited).
    PlayerClosed,
    /// `shutdown` completed (Ctrl-C).
    Interrupted,
}

/// Runs `session` until it ends. Each loop iteration picks exactly one
/// input and hands it to `handle`; `handle` itself is never inside the
/// `select!`, so no half-handled input is ever cancelled.
pub async fn run<G, P, C>(
    session: &mut ClientSession<G, P, C>,
    server_events: &mut mpsc::Receiver<ServerEvent>,
    player_events: &mut mpsc::Receiver<PlayerEvent>,
    chat_lines: &mut mpsc::Receiver<String>,
    tick: Duration,
    shutdown: impl Future<Output = ()>,
) -> Result<Ending, SessionError>
where
    G: SessionGateway + Sync,
    P: MediaPlayer + Sync,
    C: LocalClock + Sync,
{
    let mut shutdown = pin!(shutdown);
    let mut ticks = interval(tick);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut chat_open = true;
    loop {
        let input = tokio::select! {
            biased; // deterministic: shutdown, server, player, chat, tick
            () = &mut shutdown => return Ok(Ending::Interrupted),
            // A channel that ends without `Disconnected` still means the connection is gone.
            event = server_events.recv() => ClientInput::Server(event.unwrap_or(ServerEvent::Disconnected)),
            event = player_events.recv() => event.map_or(ClientInput::PlayerExited, ClientInput::Player),
            line = chat_lines.recv(), if chat_open => if let Some(line) = line {
                match ChatText::parse(&line) {
                    Ok(text) => ClientInput::Chat(text),
                    Err(ChatError::EmptyText) => continue, // a bare Enter
                    Err(e) => {
                        tracing::warn!("not sent: {e}");
                        continue;
                    }
                }
            } else {
                chat_open = false; // stdin closed: keep watching without chat
                continue;
            },
            _ = ticks.tick() => ClientInput::Tick,
        };
        match session.handle(input).await {
            Ok(Some(notice)) => report(&notice),
            Ok(None) => {}
            Err(SessionError::Player(PlayerError::Exited)) => return Ok(Ending::PlayerClosed),
            Err(e) => return Err(e),
        }
    }
}

/// Prints one chat message as `Name: text`.
pub fn print_chat(message: &ChatMessage) {
    println!("{}: {}", message.author_name, message.text.as_str());
}

fn report(notice: &Notice) {
    match notice {
        Notice::Rejected(rejection) => tracing::warn!("the server refused a request: {rejection}"),
        Notice::Chat(message) => print_chat(message),
        Notice::MediaMismatch { active } => tracing::warn!(
            "the room switched to another file ({active}); your player is held paused"
        ),
        Notice::ConnectionLost => tracing::warn!(
            "lost the connection to the server; reconnecting (your player is paused)"
        ),
        Notice::Rejoined => tracing::info!("reconnected"),
        Notice::NotConnected => tracing::warn!("not connected; that wasn't sent"),
        Notice::MemberDropped { member } => {
            tracing::info!("{} lost their connection", member.name);
        }
        Notice::MemberBack { member } => tracing::info!("{} is back", member.name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use app::client::ports::GatewayError;
    use app::client::session::{INITIAL_PINGS, JoinRequest};
    use app::testing::{
        FakeGateway, FakePlayer, FixedFingerprinter, GatewayCall, ManualLocalClock,
    };
    use domain::ids::{MemberId, RoomCode};
    use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    use domain::member::{DisplayName, Member};
    use domain::playback::PlaybackState;
    use domain::room::{ActiveMedia, Revision};
    use domain::time::{LocalInstant, Millis};
    use domain::view::RoomViewParts;
    use std::sync::Arc;

    type TestSession = ClientSession<Arc<FakeGateway>, Arc<FakePlayer>, Arc<ManualLocalClock>>;

    async fn joined() -> (TestSession, Arc<FakeGateway>, Arc<ManualLocalClock>) {
        let film = MediaFingerprint::parse("film").unwrap();
        let item = MediaItem::new(
            film.clone(),
            MediaTitle::parse("Film").unwrap(),
            Millis(5_400_000),
        )
        .unwrap();
        let code = RoomCode::parse("K7Q2XM").unwrap();
        let bo = DisplayName::parse("Bo").unwrap();
        let gateway = Arc::new(FakeGateway::new(Ok(RoomViewParts {
            disconnected: vec![],
            code: code.clone(),
            me: MemberId(2),
            host: MemberId(1),
            revision: Revision(4),
            members: vec![
                Member {
                    id: MemberId(1),
                    name: DisplayName::parse("Ana").unwrap(),
                },
                Member {
                    id: MemberId(2),
                    name: bo.clone(),
                },
            ],
            media: vec![item],
            active: Some(ActiveMedia::new(
                film.clone(),
                PlaybackState::paused(Millis(0), Millis(5_400_000)).unwrap(),
            )),
            chat: vec![],
        })));
        let clock = Arc::new(ManualLocalClock::new(LocalInstant(1_000)));
        let session = ClientSession::join(
            gateway.clone(),
            Arc::new(FakePlayer::new(Millis(5_400_000))),
            clock.clone(),
            FixedFingerprinter::new(film),
            JoinRequest {
                code,
                name: bo,
                file: "film.mkv".into(),
            },
        )
        .await
        .unwrap();
        (session, gateway, clock)
    }

    const HOUR: Duration = Duration::from_secs(3_600);

    #[tokio::test]
    async fn player_channel_closing_ends_with_player_closed() {
        let (mut session, _gateway, _clock) = joined().await;
        let (_server_tx, mut server_rx) = mpsc::channel(8);
        let (player_tx, mut player_rx) = mpsc::channel(8);
        drop(player_tx);
        let (_chat_tx, mut chat_rx) = mpsc::channel(8);
        let ending = run(
            &mut session,
            &mut server_rx,
            &mut player_rx,
            &mut chat_rx,
            HOUR,
            std::future::pending(),
        )
        .await;
        assert_eq!(ending, Ok(Ending::PlayerClosed));
    }

    #[tokio::test]
    async fn server_channel_closing_is_disconnected() {
        let (mut session, _gateway, _clock) = joined().await;
        let (server_tx, mut server_rx) = mpsc::channel(8);
        let (_player_tx, mut player_rx) = mpsc::channel(8);
        let (_chat_tx, mut chat_rx) = mpsc::channel(8);
        drop(server_tx);
        let ending = run(
            &mut session,
            &mut server_rx,
            &mut player_rx,
            &mut chat_rx,
            HOUR,
            std::future::pending(),
        )
        .await;
        assert!(matches!(
            ending,
            Err(SessionError::Gateway(GatewayError::Disconnected))
        ));
    }

    #[tokio::test]
    async fn shutdown_ends_with_interrupted() {
        let (mut session, _gateway, _clock) = joined().await;
        let (_server_tx, mut server_rx) = mpsc::channel(8);
        let (_player_tx, mut player_rx) = mpsc::channel(8);
        let (_chat_tx, mut chat_rx) = mpsc::channel(8);
        let ending = run(
            &mut session,
            &mut server_rx,
            &mut player_rx,
            &mut chat_rx,
            HOUR,
            std::future::ready(()),
        )
        .await;
        assert_eq!(ending, Ok(Ending::Interrupted));
    }

    #[tokio::test]
    async fn ticks_drive_pings() {
        let (mut session, gateway, clock) = joined().await;
        clock.set(LocalInstant(11_000));
        let (_server_tx, mut server_rx) = mpsc::channel(8);
        let (_player_tx, mut player_rx) = mpsc::channel(8);
        let (_chat_tx, mut chat_rx) = mpsc::channel(8);
        let ending = run(
            &mut session,
            &mut server_rx,
            &mut player_rx,
            &mut chat_rx,
            Duration::from_millis(10),
            tokio::time::sleep(Duration::from_millis(200)),
        )
        .await;
        assert_eq!(ending, Ok(Ending::Interrupted));
        let calls = gateway.calls();
        let pings = calls
            .iter()
            .filter(|c| matches!(c, GatewayCall::Ping(_)))
            .count();
        assert_eq!(pings, INITIAL_PINGS + 1);
        assert_eq!(calls.last(), Some(&GatewayCall::Ping(LocalInstant(11_000))));
    }

    #[tokio::test]
    async fn typed_lines_are_sent_as_chat() {
        let (mut session, gateway, _clock) = joined().await;
        let (_server_tx, mut server_rx) = mpsc::channel(8);
        let (_player_tx, mut player_rx) = mpsc::channel(8);
        let (chat_tx, mut chat_rx) = mpsc::channel(8);
        chat_tx.send("hi".to_owned()).await.unwrap();
        chat_tx.send("   ".to_owned()).await.unwrap();
        chat_tx.send("a".repeat(2001)).await.unwrap();
        let ending = run(
            &mut session,
            &mut server_rx,
            &mut player_rx,
            &mut chat_rx,
            HOUR,
            tokio::time::sleep(Duration::from_millis(100)),
        )
        .await;
        assert_eq!(ending, Ok(Ending::Interrupted));
        let chats: Vec<_> = gateway
            .calls()
            .into_iter()
            .filter(|c| matches!(c, GatewayCall::Chat(_)))
            .collect();
        assert_eq!(
            chats,
            vec![GatewayCall::Chat(ChatText::parse("hi").unwrap())]
        );
    }

    #[tokio::test]
    async fn stdin_closing_keeps_the_session() {
        let (mut session, _gateway, _clock) = joined().await;
        let (_server_tx, mut server_rx) = mpsc::channel(8);
        let (_player_tx, mut player_rx) = mpsc::channel(8);
        let (chat_tx, mut chat_rx) = mpsc::channel(8);
        drop(chat_tx);
        let ending = run(
            &mut session,
            &mut server_rx,
            &mut player_rx,
            &mut chat_rx,
            HOUR,
            tokio::time::sleep(Duration::from_millis(50)),
        )
        .await;
        assert_eq!(ending, Ok(Ending::Interrupted));
    }
}
