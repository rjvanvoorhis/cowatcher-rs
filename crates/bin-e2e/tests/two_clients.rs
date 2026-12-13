//! Two client sessions and the real server, over real sockets, in one process.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers outside #[test] fns; a panic is the failure report"
)]

use adapter_ws_client::{ConnectError, Timing as ClientTiming, WsGateway};
use adapter_ws_server::{Broadcaster, Handlers, Passphrase, Timing, router};
use app::client::ports::{MediaPlayer, ServerEvent};
use app::client::session::{ClientInput, ClientSession, CreateRequest, JoinRequest, Notice};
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
use app::testing::{
    FakePlayer, FixedFingerprinter, InMemoryRooms, ManualClock, ManualLocalClock, SequentialIds,
};
use domain::chat::{ChatMessage, ChatSeq, ChatText};
use domain::drift::PlayerStatus;
use domain::echo::PlayerCommand;
use domain::ids::MemberId;
use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
use domain::member::{DisplayName, Member};
use domain::playback::{PlaybackIntent, PlaybackState};
use domain::room::{ActiveMedia, Revision};
use domain::time::{LocalInstant, Millis, ServerInstant};
use domain::view::RoomUpdate;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(5);
const DURATION: Millis = Millis(5_400_000);

const PASSPHRASE: &str = "correct horse";

async fn start_with_clock() -> (SocketAddr, Arc<InMemoryRooms>, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new(ServerInstant(50_000)));
    let rooms = Arc::new(InMemoryRooms::new());
    let ids = Arc::new(SequentialIds::new());
    let events = Arc::new(Broadcaster::new());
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
        send_chat: SendChat::new(rooms.clone(), clock.clone(), events),
        server_time: ServerTime::new(clock.clone()),
    };
    let app = router(
        handlers,
        Some(Passphrase::new(PASSPHRASE).unwrap()),
        Timing::default(),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (addr, rooms, clock)
}

struct Client {
    session: ClientSession<WsGateway, Arc<FakePlayer>, Arc<ManualLocalClock>>,
    events: mpsc::Receiver<ServerEvent>,
    player: Arc<FakePlayer>,
    clock: Arc<ManualLocalClock>,
}

/// Handles the next `count` events (5 s timeout each); each `handle` must
/// return `Ok(None)`. Returns the events handled.
async fn pump(client: &mut Client, count: usize) -> Vec<ServerEvent> {
    let mut handled = Vec::new();
    for _ in 0..count {
        let event = timeout(WAIT, client.events.recv())
            .await
            .expect("timed out")
            .expect("event channel closed");
        let notice = client
            .session
            .handle(ClientInput::Server(event.clone()))
            .await
            .unwrap();
        assert_eq!(notice, None);
        handled.push(event);
    }
    handled
}

/// Waits for the next event (5 s timeout) without handling it.
async fn next(client: &mut Client) -> ServerEvent {
    timeout(WAIT, client.events.recv())
        .await
        .expect("timed out")
        .expect("event channel closed")
}

fn film() -> MediaFingerprint {
    MediaFingerprint::parse("film").unwrap()
}

fn name(s: &str) -> DisplayName {
    DisplayName::parse(s).unwrap()
}

fn parts(
    addr: SocketAddr,
    start: LocalInstant,
) -> (Arc<FakePlayer>, Arc<ManualLocalClock>, String) {
    (
        Arc::new(FakePlayer::new(DURATION)),
        Arc::new(ManualLocalClock::new(start)),
        format!("ws://{addr}/ws"),
    )
}

fn playback_changed(revision: u64, active: ActiveMedia) -> ServerEvent {
    ServerEvent::Update(RoomUpdate::PlaybackChanged {
        active: Some(active),
        revision: Revision(revision),
    })
}

fn film_paused(at: u64) -> ActiveMedia {
    ActiveMedia::new(film(), PlaybackState::paused(Millis(at), DURATION).unwrap())
}

fn film_playing(from: u64, since: u64) -> ActiveMedia {
    ActiveMedia::new(
        film(),
        PlaybackState::playing(Millis(from), ServerInstant(since), DURATION).unwrap(),
    )
}

async fn host_creates(addr: SocketAddr) -> Client {
    let (player, clock, url) = parts(addr, LocalInstant(1_000));
    let (gateway, events) = WsGateway::connect(&url, Some(PASSPHRASE)).await.unwrap();
    let session = ClientSession::create(
        gateway,
        player.clone(),
        clock.clone(),
        FixedFingerprinter::new(film()),
        CreateRequest {
            name: name("Ana"),
            title: MediaTitle::parse("Film").unwrap(),
            file: "film.mkv".into(),
        },
    )
    .await
    .unwrap();
    let mut ana = Client {
        session,
        events,
        player,
        clock,
    };
    let handled = pump(&mut ana, 9).await;
    let accepted = ServerEvent::Accepted {
        revision: Revision(1),
    };
    let added = ServerEvent::Update(RoomUpdate::MediaAdded {
        item: MediaItem::new(film(), MediaTitle::parse("Film").unwrap(), DURATION).unwrap(),
        revision: Revision(1),
    });
    let accepted_select = ServerEvent::Accepted {
        revision: Revision(2),
    };
    let changed = playback_changed(2, film_paused(0));
    let pong = ServerEvent::Pong {
        sent: LocalInstant(1_000),
        server: ServerInstant(50_000),
    };
    assert_eq!(handled.iter().filter(|e| **e == accepted).count(), 1);
    assert_eq!(handled.iter().filter(|e| **e == added).count(), 1);
    assert_eq!(handled.iter().filter(|e| **e == accepted_select).count(), 1);
    assert_eq!(handled.iter().filter(|e| **e == changed).count(), 1);
    assert_eq!(handled.iter().filter(|e| **e == pong).count(), 5);
    assert_eq!(ana.session.offset().map(|o| o.offset_ms()), Some(49_000));
    assert_eq!(ana.player.take_commands(), Vec::<PlayerCommand>::new());
    assert_eq!(ana.session.view().revision(), Revision(2));
    ana
}

async fn guest_joins(addr: SocketAddr, ana: &mut Client) -> Client {
    let (player, clock, url) = parts(addr, LocalInstant(7_000));
    let connected = WsGateway::connect(&url, Some(PASSPHRASE)).await.unwrap();
    guest_joins_with(player, clock, connected, ana).await
}

async fn guest_joins_with(
    player: Arc<FakePlayer>,
    clock: Arc<ManualLocalClock>,
    (gateway, events): (WsGateway, mpsc::Receiver<ServerEvent>),
    ana: &mut Client,
) -> Client {
    let session = ClientSession::join(
        gateway,
        player.clone(),
        clock.clone(),
        FixedFingerprinter::new(film()),
        JoinRequest {
            code: ana.session.view().code().clone(),
            name: name("Bo"),
            file: "film.mkv".into(),
        },
    )
    .await
    .unwrap();
    let mut bo = Client {
        session,
        events,
        player,
        clock,
    };
    let pong = ServerEvent::Pong {
        sent: LocalInstant(7_000),
        server: ServerInstant(50_000),
    };
    assert_eq!(pump(&mut bo, 5).await, vec![pong; 5]);
    assert_eq!(bo.session.offset().map(|o| o.offset_ms()), Some(43_000));
    assert_eq!(bo.session.view().revision(), Revision(3));
    assert_eq!(bo.session.view().me(), MemberId(2));
    assert_eq!(bo.player.take_commands(), Vec::<PlayerCommand>::new());
    let joined = ServerEvent::Update(RoomUpdate::MemberJoined {
        member: Member {
            id: MemberId(2),
            name: name("Bo"),
        },
        revision: Revision(3),
    });
    assert_eq!(pump(ana, 1).await, vec![joined]);
    bo
}

async fn ana_plays(ana: &mut Client, bo: &mut Client) {
    let notice = ana
        .session
        .handle(ClientInput::Request(PlaybackIntent::Play))
        .await
        .unwrap();
    assert_eq!(notice, None);
    let changed = playback_changed(4, film_playing(0, 50_000));
    let accepted = ServerEvent::Accepted {
        revision: Revision(4),
    };
    assert_eq!(pump(ana, 2).await, vec![accepted, changed.clone()]);
    assert_eq!(ana.player.take_commands(), vec![PlayerCommand::Resume]);
    assert_eq!(pump(bo, 1).await, vec![changed]);
    assert_eq!(bo.player.take_commands(), vec![PlayerCommand::Resume]);
}

fn playing_at(position: u64) -> PlayerStatus {
    PlayerStatus {
        position: Millis(position),
        paused: false,
        seeking: false,
    }
}

async fn bo_pauses(server_clock: &ManualClock, ana: &mut Client, bo: &mut Client) {
    let by = Millis(10_000);
    server_clock.advance(by);
    ana.clock.advance(by);
    bo.clock.advance(by);
    ana.player.set_status(playing_at(9_000));
    bo.player.set_status(playing_at(10_000));

    let notice = bo
        .session
        .handle(ClientInput::Request(PlaybackIntent::Pause))
        .await
        .unwrap();
    assert_eq!(notice, None);
    let changed = playback_changed(5, film_paused(10_000));
    let accepted = ServerEvent::Accepted {
        revision: Revision(5),
    };
    assert_eq!(pump(bo, 2).await, vec![accepted, changed.clone()]);
    assert_eq!(bo.player.take_commands(), vec![PlayerCommand::Pause]);
    assert_eq!(pump(ana, 1).await, vec![changed]);
    assert_eq!(
        ana.player.take_commands(),
        vec![PlayerCommand::Seek(Millis(10_000)), PlayerCommand::Pause]
    );
    let settled = PlayerStatus {
        position: Millis(10_000),
        paused: true,
        seeking: false,
    };
    assert_eq!(ana.player.status().await, Ok(settled));
    assert_eq!(bo.player.status().await, Ok(settled));
}

async fn bo_chats(ana: &mut Client, bo: &mut Client) {
    let text = ChatText::parse("hi Ana").unwrap();
    assert_eq!(
        bo.session
            .handle(ClientInput::Chat(text.clone()))
            .await
            .unwrap(),
        None
    );
    let message = ChatMessage {
        seq: ChatSeq(1),
        author: MemberId(2),
        author_name: name("Bo"),
        text,
        sent_at: ServerInstant(60_000),
    };
    assert_eq!(
        pump(bo, 1).await,
        vec![ServerEvent::Accepted {
            revision: Revision(5)
        }]
    );
    for client in [&mut *bo, &mut *ana] {
        let event = next(client).await;
        assert_eq!(event, ServerEvent::Chat(message.clone()));
        let notice = client
            .session
            .handle(ClientInput::Server(event))
            .await
            .unwrap();
        assert_eq!(notice, Some(Notice::Chat(message.clone())));
        assert_eq!(client.session.view().chat(), std::slice::from_ref(&message));
        assert_eq!(client.player.take_commands(), Vec::<PlayerCommand>::new());
    }
}

async fn both_leave(ana: Client, mut bo: Client, rooms: &InMemoryRooms) {
    let Client {
        session,
        mut events,
        ..
    } = ana;
    session.leave().await;
    assert_eq!(timeout(WAIT, events.recv()).await.expect("timed out"), None);
    let left = ServerEvent::Update(RoomUpdate::MemberLeft {
        member: MemberId(1),
        host: MemberId(2),
        revision: Revision(6),
    });
    assert_eq!(pump(&mut bo, 1).await, vec![left]);
    assert!(bo.session.view().is_host());
    assert_eq!(bo.session.view().members().len(), 1);

    bo.session.leave().await;
    timeout(WAIT, async {
        while !rooms.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("room was not removed");
}

#[tokio::test]
async fn two_clients_stay_in_step() {
    let (addr, rooms, server_clock) = start_with_clock().await;
    let mut ana = host_creates(addr).await;
    let mut bo = guest_joins(addr, &mut ana).await;
    ana_plays(&mut ana, &mut bo).await;
    bo_pauses(&server_clock, &mut ana, &mut bo).await;
    bo_chats(&mut ana, &mut bo).await;
    both_leave(ana, bo, &rooms).await;
}

#[tokio::test]
async fn a_wrong_passphrase_is_refused() {
    let (addr, _rooms, _clock) = start_with_clock().await;
    let url = format!("ws://{addr}/ws");
    let wrong = WsGateway::connect(&url, Some("wrong")).await.map(|_| ());
    assert!(
        matches!(wrong, Err(ConnectError::WrongPassphrase)),
        "unexpected: {wrong:?}"
    );
    let missing = WsGateway::connect(&url, None).await.map(|_| ());
    assert!(
        matches!(missing, Err(ConnectError::WrongPassphrase)),
        "unexpected: {missing:?}"
    );
}

/// A TCP proxy in front of the server whose connections can all be cut at
/// once. The listener keeps accepting, so a redial goes through.
struct Proxy {
    addr: SocketAddr,
    tasks: Arc<Mutex<Vec<AbortHandle>>>,
}

impl Proxy {
    async fn start(upstream: SocketAddr) -> Proxy {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let tasks: Arc<Mutex<Vec<AbortHandle>>> = Arc::default();
        let kept = tasks.clone();
        tokio::spawn(async move {
            while let Ok((mut down, _)) = listener.accept().await {
                let Ok(mut up) = tokio::net::TcpStream::connect(upstream).await else {
                    continue;
                };
                let task = tokio::spawn(async move {
                    let _ = tokio::io::copy_bidirectional(&mut down, &mut up).await;
                });
                kept.lock().unwrap().push(task.abort_handle());
            }
        });
        Proxy { addr, tasks }
    }

    /// Drops every proxied connection (both sockets of each).
    fn cut(&self) {
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
    }
}

#[tokio::test]
async fn a_dropped_guest_rejoins() {
    let (addr, rooms, server_clock) = start_with_clock().await;
    let proxy = Proxy::start(addr).await;
    let mut ana = host_creates(addr).await;

    let (player, clock, url) = parts(proxy.addr, LocalInstant(7_000));
    let timing = ClientTiming {
        first_retry: Duration::from_millis(20),
        max_retry: Duration::from_millis(100),
        ..ClientTiming::default()
    };
    let connected = WsGateway::connect_with(&url, Some(PASSPHRASE), timing)
        .await
        .unwrap();
    let mut bo = guest_joins_with(player, clock, connected, &mut ana).await;
    ana_plays(&mut ana, &mut bo).await;

    server_clock.advance(Millis(5_000));
    proxy.cut();

    // Ana sees Bo drop, and the room auto-pause.
    let dropped = next(&mut ana).await;
    let bo_member = Member {
        id: MemberId(2),
        name: name("Bo"),
    };
    assert_eq!(
        dropped,
        ServerEvent::Update(RoomUpdate::MemberDisconnected {
            member: MemberId(2),
            revision: Revision(5),
        })
    );
    let notice = ana
        .session
        .handle(ClientInput::Server(dropped))
        .await
        .unwrap();
    assert_eq!(
        notice,
        Some(Notice::MemberDropped {
            member: bo_member.clone()
        })
    );
    let paused = playback_changed(6, film_paused(5_000));
    assert_eq!(pump(&mut ana, 1).await, vec![paused]);

    // Bo notices, pauses his player, and rejoins.
    let lost = next(&mut bo).await;
    assert_eq!(lost, ServerEvent::ConnectionLost);
    let notice = bo.session.handle(ClientInput::Server(lost)).await.unwrap();
    assert_eq!(notice, Some(Notice::ConnectionLost));
    assert!(bo.player.take_commands().contains(&PlayerCommand::Pause));
    let rejoined = next(&mut bo).await;
    assert!(matches!(rejoined, ServerEvent::Rejoined(_)));
    let notice = bo
        .session
        .handle(ClientInput::Server(rejoined))
        .await
        .unwrap();
    assert_eq!(notice, Some(Notice::Rejoined));
    assert_eq!(bo.session.view().revision(), Revision(7));
    assert_eq!(bo.session.view().active(), Some(&film_paused(5_000)));
    assert!(bo.session.is_online());
    // The pongs of the ping burst; corrections are not asserted (the offline
    // pause's echo is still pending under a manual clock).
    pump(&mut bo, 5).await;

    // Ana sees Bo come back.
    let back = next(&mut ana).await;
    assert_eq!(
        back,
        ServerEvent::Update(RoomUpdate::MemberReconnected {
            member: MemberId(2),
            revision: Revision(7),
        })
    );
    let notice = ana.session.handle(ClientInput::Server(back)).await.unwrap();
    assert_eq!(notice, Some(Notice::MemberBack { member: bo_member }));
    assert_eq!(ana.session.view().revision(), Revision(7));
    assert_eq!(bo.session.view().revision(), Revision(7));

    ana.session.leave().await;
    bo.session.leave().await;
    timeout(WAIT, async {
        while !rooms.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("room was not removed");
}
