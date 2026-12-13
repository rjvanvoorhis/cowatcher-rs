//! Feeds the session its inputs (server events, player events, a timer
//! tick) until the player closes, the user interrupts, or the session fails.

use app::client::ports::{LocalClock, MediaPlayer, PlayerError, ServerEvent, SessionGateway};
use app::client::session::{ClientInput, ClientSession, Notice, SessionError};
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
/// `select!`, so no half-handled input is ever cancelled. After every
/// handled input (ticks included) `after` sees the session and the notice,
/// if any, so each front end renders in its own way.
///
/// # Errors
///
/// The session failed: the gateway disconnected for good, or the player
/// failed in a way other than exiting.
pub async fn run<G, P, C>(
    session: &mut ClientSession<G, P, C>,
    server_events: &mut mpsc::Receiver<ServerEvent>,
    player_events: &mut mpsc::Receiver<PlayerEvent>,
    inputs: &mut mpsc::Receiver<ClientInput>,
    tick: Duration,
    shutdown: impl Future<Output = ()>,
    mut after: impl FnMut(&ClientSession<G, P, C>, Option<Notice>),
) -> Result<Ending, SessionError>
where
    G: SessionGateway + Sync,
    P: MediaPlayer + Sync,
    C: LocalClock + Sync,
{
    let mut shutdown = pin!(shutdown);
    let mut ticks = interval(tick);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut inputs_open = true;
    loop {
        let input = tokio::select! {
            biased; // deterministic: shutdown, server, player, inputs, tick
            () = &mut shutdown => return Ok(Ending::Interrupted),
            // A channel that ends without `Disconnected` still means the connection is gone.
            event = server_events.recv() => ClientInput::Server(event.unwrap_or(ServerEvent::Disconnected)),
            event = player_events.recv() => event.map_or(ClientInput::PlayerExited, ClientInput::Player),
            input = inputs.recv(), if inputs_open => if let Some(input) = input {
                input
            } else {
                inputs_open = false; // the front end has no more input: keep watching
                continue;
            },
            _ = ticks.tick() => ClientInput::Tick,
        };
        match session.handle(input).await {
            Ok(notice) => after(&*session, notice),
            Err(SessionError::Player(PlayerError::Exited)) => return Ok(Ending::PlayerClosed),
            Err(e) => return Err(e),
        }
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
    use domain::chat::{ChatMessage, ChatSeq, ChatText};
    use domain::ids::{MemberId, RoomCode};
    use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
    use domain::member::{DisplayName, Member};
    use domain::playback::PlaybackState;
    use domain::room::{ActiveMedia, Revision};
    use domain::time::{LocalInstant, Millis, ServerInstant};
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

    fn noop<G, P, C>(_: &ClientSession<G, P, C>, _: Option<Notice>) {}

    #[tokio::test]
    async fn player_channel_closing_ends_with_player_closed() {
        let (mut session, _gateway, _clock) = joined().await;
        let (_server_tx, mut server_rx) = mpsc::channel(8);
        let (player_tx, mut player_rx) = mpsc::channel(8);
        drop(player_tx);
        let (_inputs_tx, mut inputs_rx) = mpsc::channel(8);
        let ending = run(
            &mut session,
            &mut server_rx,
            &mut player_rx,
            &mut inputs_rx,
            HOUR,
            std::future::pending(),
            noop,
        )
        .await;
        assert_eq!(ending, Ok(Ending::PlayerClosed));
    }

    #[tokio::test]
    async fn server_channel_closing_is_disconnected() {
        let (mut session, _gateway, _clock) = joined().await;
        let (server_tx, mut server_rx) = mpsc::channel(8);
        let (_player_tx, mut player_rx) = mpsc::channel(8);
        let (_inputs_tx, mut inputs_rx) = mpsc::channel(8);
        drop(server_tx);
        let ending = run(
            &mut session,
            &mut server_rx,
            &mut player_rx,
            &mut inputs_rx,
            HOUR,
            std::future::pending(),
            noop,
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
        let (_inputs_tx, mut inputs_rx) = mpsc::channel(8);
        let ending = run(
            &mut session,
            &mut server_rx,
            &mut player_rx,
            &mut inputs_rx,
            HOUR,
            std::future::ready(()),
            noop,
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
        let (_inputs_tx, mut inputs_rx) = mpsc::channel(8);
        let ending = run(
            &mut session,
            &mut server_rx,
            &mut player_rx,
            &mut inputs_rx,
            Duration::from_millis(10),
            tokio::time::sleep(Duration::from_millis(200)),
            noop,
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
    async fn chat_inputs_are_sent_as_chat() {
        let (mut session, gateway, _clock) = joined().await;
        let (_server_tx, mut server_rx) = mpsc::channel(8);
        let (_player_tx, mut player_rx) = mpsc::channel(8);
        let (inputs_tx, mut inputs_rx) = mpsc::channel(8);
        let hi = ChatText::parse("hi").unwrap();
        inputs_tx.send(ClientInput::Chat(hi)).await.unwrap();
        let ending = run(
            &mut session,
            &mut server_rx,
            &mut player_rx,
            &mut inputs_rx,
            HOUR,
            tokio::time::sleep(Duration::from_millis(100)),
            noop,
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
    async fn closed_inputs_keep_the_loop_running() {
        let (mut session, _gateway, _clock) = joined().await;
        let (_server_tx, mut server_rx) = mpsc::channel(8);
        let (_player_tx, mut player_rx) = mpsc::channel(8);
        let (inputs_tx, mut inputs_rx) = mpsc::channel(8);
        drop(inputs_tx);
        let ending = run(
            &mut session,
            &mut server_rx,
            &mut player_rx,
            &mut inputs_rx,
            HOUR,
            tokio::time::sleep(Duration::from_millis(50)),
            noop,
        )
        .await;
        assert_eq!(ending, Ok(Ending::Interrupted));
    }

    #[tokio::test]
    async fn after_sees_every_handled_input() {
        let (mut session, _gateway, _clock) = joined().await;
        let (server_tx, mut server_rx) = mpsc::channel(8);
        let (_player_tx, mut player_rx) = mpsc::channel(8);
        let (_inputs_tx, mut inputs_rx) = mpsc::channel(8);
        let ana = DisplayName::parse("Ana").unwrap();
        let message = ChatMessage {
            seq: ChatSeq(1),
            author: MemberId(1),
            author_name: ana,
            text: ChatText::parse("hello").unwrap(),
            sent_at: ServerInstant(1_000),
        };
        server_tx
            .send(ServerEvent::Chat(message.clone()))
            .await
            .unwrap();
        let mut notices = Vec::new();
        let ending = run(
            &mut session,
            &mut server_rx,
            &mut player_rx,
            &mut inputs_rx,
            Duration::from_millis(10),
            tokio::time::sleep(Duration::from_millis(100)),
            |_, notice| notices.push(notice),
        )
        .await;
        assert_eq!(ending, Ok(Ending::Interrupted));
        assert_eq!(notices.first(), Some(&Some(Notice::Chat(message))));
        assert!(notices.contains(&None), "ticks call after with None");
    }
}
