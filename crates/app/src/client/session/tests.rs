//! Scenario tests for `ClientSession` (letters match the plan's table).

use super::*;
use crate::client::ports::{RejectReason, ServerEvent};
use crate::testing::{FakeGateway, FakePlayer, FixedFingerprinter, GatewayCall, ManualLocalClock};
use domain::chat::{ChatMessage, ChatSeq, ChatText};
use domain::drift::PlayerStatus;
use domain::echo::ECHO_WINDOW;
use domain::echo::PlayerCommand;
use domain::ids::MemberId;
use domain::member::Member;
use domain::playback::PlaybackState;
use domain::room::{ActiveMedia, Revision};
use domain::view::RoomViewParts;
use std::path::PathBuf;
use std::sync::Arc;

type Session =
    ClientSession<Arc<FakeGateway>, Arc<FakePlayer>, Arc<ManualLocalClock>, FixedFingerprinter>;
type TestResult = Result<(), Box<dyn std::error::Error>>;

const FILM_MS: u64 = 5_400_000;

struct Fx {
    gateway: Arc<FakeGateway>,
    player: Arc<FakePlayer>,
    clock: Arc<ManualLocalClock>,
    session: Session,
}

fn fp(name: &str) -> Result<MediaFingerprint, MediaError> {
    MediaFingerprint::parse(name)
}

fn item(name: &str, title: &str, ms: u64) -> Result<MediaItem, Box<dyn std::error::Error>> {
    Ok(MediaItem::new(
        fp(name)?,
        MediaTitle::parse(title)?,
        Millis(ms),
    )?)
}

fn member(id: u64, name: &str) -> Result<Member, Box<dyn std::error::Error>> {
    Ok(Member {
        id: MemberId(id),
        name: DisplayName::parse(name)?,
    })
}

fn parts() -> Result<RoomViewParts, Box<dyn std::error::Error>> {
    Ok(RoomViewParts {
        disconnected: vec![],
        code: RoomCode::parse("K7Q2XM")?,
        me: MemberId(2),
        host: MemberId(1),
        revision: Revision(4),
        members: vec![member(1, "Ana")?, member(2, "Bo")?],
        media: vec![
            item("film", "Film", FILM_MS)?,
            item("other", "Other", 3_000_000)?,
        ],
        active: Some(ActiveMedia::new(
            fp("film")?,
            PlaybackState::paused(Millis(0), Millis(FILM_MS))?,
        )),
        chat: vec![],
    })
}

/// Joined (or, for `me == 1`, the host's view), with no copy and no player attached.
async fn bare(
    parts: RoomViewParts,
    fingerprinter: FixedFingerprinter,
) -> Result<Fx, Box<dyn std::error::Error>> {
    let gateway = Arc::new(FakeGateway::new(Ok(parts)));
    let player = Arc::new(FakePlayer::new(Millis(FILM_MS)));
    let clock = Arc::new(ManualLocalClock::new(LocalInstant(1_000)));
    let session = ClientSession::join(
        gateway.clone(),
        clock.clone(),
        fingerprinter,
        RoomCode::parse("K7Q2XM")?,
        DisplayName::parse("Bo")?,
    )
    .await?;
    Ok(Fx {
        gateway,
        player,
        clock,
        session,
    })
}

/// `bare`, then picks `film.mkv` and attaches the fixture's player.
async fn with_player(
    parts: RoomViewParts,
    fingerprinter: FixedFingerprinter,
) -> Result<Fx, Box<dyn std::error::Error>> {
    let mut fx = bare(parts, fingerprinter).await?;
    fx.session
        .handle(ClientInput::PickCopy("film.mkv".into()))
        .await?;
    fx.session.attach_player(fx.player.clone()).await?;
    Ok(fx)
}

async fn fixture_with(fingerprinter: FixedFingerprinter) -> Result<Fx, Box<dyn std::error::Error>> {
    with_player(parts()?, fingerprinter).await
}

fn parts_as(me: u64) -> Result<RoomViewParts, Box<dyn std::error::Error>> {
    let mut parts = parts()?;
    parts.me = MemberId(me);
    Ok(parts)
}

fn new_file_fingerprinter() -> Result<FixedFingerprinter, MediaError> {
    Ok(FixedFingerprinter::new(fp("film")?).with("new.mkv", fp("new")?))
}

fn share_new() -> Result<ClientInput, Box<dyn std::error::Error>> {
    Ok(ClientInput::Share {
        file: "new.mkv".into(),
        title: MediaTitle::parse("New")?,
    })
}

async fn fixture() -> Result<Fx, Box<dyn std::error::Error>> {
    fixture_with(FixedFingerprinter::new(fp("film")?)).await
}

fn pong(sent: u64, server: u64) -> ClientInput {
    ClientInput::Server(ServerEvent::Pong {
        sent: LocalInstant(sent),
        server: ServerInstant(server),
    })
}

async fn synced() -> Result<Fx, Box<dyn std::error::Error>> {
    let mut fx = fixture().await?;
    fx.clock.set(LocalInstant(1_200));
    fx.session.handle(pong(1_000, 50_120)).await?;
    let _ = fx.gateway.take_calls();
    let _ = fx.player.take_commands();
    Ok(fx)
}

fn update(update: RoomUpdate) -> ClientInput {
    ClientInput::Server(ServerEvent::Update(update))
}

fn playback_changed(
    name: &str,
    state: PlaybackState,
    revision: u64,
) -> Result<ClientInput, Box<dyn std::error::Error>> {
    Ok(update(RoomUpdate::PlaybackChanged {
        active: Some(ActiveMedia::new(fp(name)?, state)),
        revision: Revision(revision),
    }))
}

fn play(revision: u64) -> Result<ClientInput, Box<dyn std::error::Error>> {
    playback_changed(
        "film",
        PlaybackState::playing(Millis(0), ServerInstant(50_000), Millis(FILM_MS))?,
        revision,
    )
}

fn status(position: u64, paused: bool) -> PlayerStatus {
    PlayerStatus {
        position: Millis(position),
        paused,
        seeking: false,
    }
}

fn intents(fx: &Fx) -> Vec<GatewayCall> {
    fx.gateway
        .calls()
        .into_iter()
        .filter(|c| matches!(c, GatewayCall::Intent(_)))
        .collect()
}

/// Synced, clock at `10_980`, `play(5)` applied: commands are `[Seek(10_000), Resume]`.
async fn after_remote_play() -> Result<Fx, Box<dyn std::error::Error>> {
    let mut fx = synced().await?;
    fx.clock.set(LocalInstant(10_980));
    fx.session.handle(play(5)?).await?;
    Ok(fx)
}

#[tokio::test]
async fn c_pong_gives_an_offset() -> TestResult {
    let mut fx = fixture().await?;
    assert_eq!(fx.session.offset(), None);
    fx.clock.set(LocalInstant(1_200));
    fx.session.handle(pong(1_000, 50_120)).await?;
    let offset = fx.session.offset().ok_or("no offset")?;
    assert_eq!(offset.offset_ms(), 49_020);
    assert_eq!(offset.uncertainty(), Millis(100));
    Ok(())
}

#[tokio::test]
async fn d_remote_play_corrects_the_player() -> TestResult {
    let mut fx = synced().await?;
    fx.clock.set(LocalInstant(10_980));
    assert_eq!(fx.session.handle(play(5)?).await?, None);
    assert_eq!(
        fx.player.commands(),
        vec![PlayerCommand::Seek(Millis(10_000)), PlayerCommand::Resume]
    );
    assert_eq!(fx.session.view().revision(), Revision(5));
    Ok(())
}

#[tokio::test]
async fn e_echoes_are_not_sent_as_intents() -> TestResult {
    let mut fx = after_remote_play().await?;
    fx.clock.set(LocalInstant(11_000));
    fx.session
        .handle(ClientInput::Player(PlayerEvent::Seeked {
            to: Millis(10_000),
        }))
        .await?;
    fx.session
        .handle(ClientInput::Player(PlayerEvent::Resumed))
        .await?;
    assert_eq!(intents(&fx), vec![]);
    Ok(())
}

#[tokio::test]
async fn f_lost_echoes_expire_then_correction_resumes() -> TestResult {
    let mut fx = after_remote_play().await?;
    let _ = fx.player.take_commands();
    fx.player.set_status(status(0, true));
    fx.clock.set(LocalInstant(13_980));
    fx.session.handle(ClientInput::Tick).await?;
    assert_eq!(fx.player.commands(), vec![]);
    fx.clock.set(LocalInstant(13_981));
    fx.session.handle(ClientInput::Tick).await?;
    assert_eq!(
        fx.player.commands(),
        vec![PlayerCommand::Seek(Millis(13_001)), PlayerCommand::Resume]
    );
    Ok(())
}

#[tokio::test]
async fn g_user_pause_holds_correction_until_settled() -> TestResult {
    let mut fx = after_remote_play().await?;
    fx.clock.set(LocalInstant(11_000));
    for event in [
        PlayerEvent::Seeked { to: Millis(10_000) },
        PlayerEvent::Resumed,
    ] {
        fx.session.handle(ClientInput::Player(event)).await?;
    }
    let _ = fx.gateway.take_calls();
    let _ = fx.player.take_commands();
    fx.player.set_status(status(10_500, true));
    fx.clock.set(LocalInstant(11_480));

    fx.session
        .handle(ClientInput::Player(PlayerEvent::Paused))
        .await?;
    assert_eq!(
        intents(&fx),
        vec![GatewayCall::Intent(PlaybackIntent::Pause)]
    );
    assert_eq!(fx.player.commands(), vec![]);

    fx.clock.set(LocalInstant(11_500));
    fx.session.handle(ClientInput::Tick).await?;
    assert_eq!(fx.player.commands(), vec![]);

    let accepted = ClientInput::Server(ServerEvent::Accepted {
        revision: Revision(6),
    });
    fx.session.handle(accepted).await?;
    assert_eq!(fx.player.commands(), vec![]);

    let paused = playback_changed(
        "film",
        PlaybackState::paused(Millis(10_550), Millis(FILM_MS))?,
        6,
    )?;
    fx.session.handle(paused).await?;
    assert_eq!(fx.player.commands(), vec![]);
    Ok(())
}

#[tokio::test]
async fn h_own_request_holds_correction_until_accepted() -> TestResult {
    let mut fx = synced().await?;
    fx.player.set_status(status(0, false));
    fx.session
        .handle(ClientInput::Request(PlaybackIntent::Pause))
        .await?;
    assert_eq!(
        intents(&fx),
        vec![GatewayCall::Intent(PlaybackIntent::Pause)]
    );
    assert_eq!(fx.player.commands(), vec![]);
    let accepted = ClientInput::Server(ServerEvent::Accepted {
        revision: Revision(4),
    });
    fx.session.handle(accepted).await?;
    assert_eq!(fx.player.commands(), vec![PlayerCommand::Pause]);
    Ok(())
}

#[tokio::test]
async fn i_rejection_is_a_notice() -> TestResult {
    let mut fx = synced().await?;
    fx.session
        .handle(ClientInput::Request(PlaybackIntent::Play))
        .await?;
    let rejection = Rejection {
        reason: RejectReason::NoActiveMedia,
        message: "x".into(),
    };
    let notice = fx
        .session
        .handle(ClientInput::Server(ServerEvent::Rejected(
            rejection.clone(),
        )))
        .await?;
    assert_eq!(notice, Some(Notice::Rejected(rejection)));
    Ok(())
}

#[tokio::test]
async fn j_gap_ends_the_session() -> TestResult {
    let mut fx = synced().await?;
    let joined = update(RoomUpdate::MemberJoined {
        member: member(3, "Cy")?,
        revision: Revision(6),
    });
    assert_eq!(
        fx.session.handle(joined).await,
        Err(SessionError::View(ViewError::Gap {
            expected: Revision(5),
            got: Revision(6)
        }))
    );
    Ok(())
}

#[tokio::test]
async fn k_stale_update_changes_nothing() -> TestResult {
    let mut fx = synced().await?;
    let before = fx.session.view().clone();
    let joined = update(RoomUpdate::MemberJoined {
        member: member(3, "Cy")?,
        revision: Revision(4),
    });
    assert_eq!(fx.session.handle(joined).await?, None);
    assert_eq!(fx.session.view(), &before);
    Ok(())
}

#[tokio::test]
async fn l_other_media_closes_the_player() -> TestResult {
    let mut fx = synced().await?;
    fx.player.set_status(status(0, false));
    let other_paused = playback_changed(
        "other",
        PlaybackState::paused(Millis(0), Millis(3_000_000))?,
        5,
    )?;
    let notice = fx.session.handle(other_paused).await?;
    assert_eq!(
        notice,
        Some(Notice::MediaMismatch {
            active: fp("other")?
        })
    );
    assert!(!fx.session.active_is_local());
    assert!(!fx.session.has_player());
    assert_eq!(fx.player.commands(), vec![]);

    fx.session
        .handle(ClientInput::Player(PlayerEvent::Resumed))
        .await?;
    assert_eq!(intents(&fx), vec![]);

    let other_playing = playback_changed(
        "other",
        PlaybackState::playing(Millis(0), ServerInstant(50_000), Millis(3_000_000))?,
        6,
    )?;
    assert_eq!(fx.session.handle(other_playing).await?, None);
    Ok(())
}

#[tokio::test]
async fn m_no_offset_no_correction() -> TestResult {
    let mut fx = fixture().await?;
    fx.clock.set(LocalInstant(10_980));
    fx.session.handle(play(5)?).await?;
    assert_eq!(fx.player.commands(), vec![]);
    Ok(())
}

#[tokio::test]
async fn n_pings_every_interval() -> TestResult {
    let mut fx = synced().await?;
    for at in [10_999, 11_000, 20_999, 21_000] {
        fx.clock.set(LocalInstant(at));
        fx.session.handle(ClientInput::Tick).await?;
    }
    assert_eq!(
        fx.gateway.calls(),
        vec![
            GatewayCall::Ping(LocalInstant(11_000)),
            GatewayCall::Ping(LocalInstant(21_000))
        ]
    );
    Ok(())
}

#[tokio::test]
async fn o_oldest_sample_is_dropped_beyond_the_cap() -> TestResult {
    let mut fx = fixture().await?;
    fx.session.handle(pong(1_000, 50_000)).await?; // rtt 0 at clock 1_000
    for i in 1..=16_u64 {
        let sent = 2_000 * i;
        fx.clock.set(LocalInstant(sent + 200));
        fx.session.handle(pong(sent, sent + 49_100)).await?;
        let offset = fx.session.offset().ok_or("no offset")?;
        assert_eq!(offset.offset_ms(), 49_000, "i = {i}");
        // The zero-rtt sample wins until it is dropped by the 17th sample.
        let expected = if i == 16 { Millis(100) } else { Millis(0) };
        assert_eq!(offset.uncertainty(), expected, "i = {i}");
    }
    Ok(())
}

#[tokio::test]
async fn p_disconnect_ends_the_session() -> TestResult {
    let mut fx = synced().await?;
    assert_eq!(
        fx.session
            .handle(ClientInput::Server(ServerEvent::Disconnected))
            .await,
        Err(SessionError::Gateway(GatewayError::Disconnected))
    );
    assert_eq!(
        fx.session.handle(ClientInput::PlayerExited).await,
        Ok(Some(Notice::PlayerClosed))
    );
    fx.gateway.disconnect();
    assert_eq!(
        fx.session
            .handle(ClientInput::Request(PlaybackIntent::Play))
            .await,
        Err(SessionError::Gateway(GatewayError::Disconnected))
    );
    Ok(())
}

#[tokio::test]
async fn q_stop_sharing_closes_the_player() -> TestResult {
    let mut fx = synced().await?;
    fx.player.set_status(status(0, false));
    let cleared = update(RoomUpdate::PlaybackChanged {
        active: None,
        revision: Revision(5),
    });
    assert_eq!(fx.session.handle(cleared).await?, None);
    assert!(!fx.session.has_player());
    assert!(!fx.session.wants_player());
    Ok(())
}

#[tokio::test]
async fn r_fingerprint_failure_is_a_notice() -> TestResult {
    let mut fx = bare(parts()?, FixedFingerprinter::failing("x")).await?;
    let notice = fx
        .session
        .handle(ClientInput::PickCopy("film.mkv".into()))
        .await?;
    assert!(matches!(
        notice,
        Some(Notice::CannotWatch(WatchError::Fingerprint(_)))
    ));
    assert_eq!(fx.session.local_media(), None);
    assert!(!fx.session.wants_player());
    Ok(())
}

#[tokio::test]
async fn s_leave_closes_the_connection() -> TestResult {
    let fx = synced().await?;
    let gateway = fx.gateway.clone();
    fx.session.leave().await;
    assert_eq!(gateway.calls().last(), Some(&GatewayCall::Leave));
    Ok(())
}

#[tokio::test]
async fn t_chat_is_sent_and_holds_correction_until_accepted() -> TestResult {
    let mut fx = synced().await?;
    fx.player.set_status(status(0, false));
    let notice = fx
        .session
        .handle(ClientInput::Chat(ChatText::parse("hi")?))
        .await?;
    assert_eq!(notice, None);
    assert_eq!(
        fx.gateway.calls(),
        vec![GatewayCall::Chat(ChatText::parse("hi")?)]
    );
    assert_eq!(fx.player.commands(), vec![]);
    let accepted = ClientInput::Server(ServerEvent::Accepted {
        revision: Revision(4),
    });
    fx.session.handle(accepted).await?;
    assert_eq!(fx.player.commands(), vec![PlayerCommand::Pause]);
    Ok(())
}

#[tokio::test]
async fn u_incoming_chat_is_a_notice_once() -> TestResult {
    let mut fx = synced().await?;
    let message = ChatMessage {
        seq: ChatSeq(1),
        author: MemberId(1),
        author_name: DisplayName::parse("Ana")?,
        text: ChatText::parse("hi")?,
        sent_at: ServerInstant(50_000),
    };
    let input = ClientInput::Server(ServerEvent::Chat(message.clone()));
    let notice = fx.session.handle(input.clone()).await?;
    assert_eq!(notice, Some(Notice::Chat(message.clone())));
    assert_eq!(fx.session.view().chat(), [message]);
    assert_eq!(fx.session.view().revision(), Revision(4));
    assert_eq!(fx.session.handle(input).await?, None);
    assert_eq!(fx.session.view().chat().len(), 1);
    Ok(())
}

fn chat_from(
    author: u64,
    name: &str,
    text: &str,
) -> Result<ChatMessage, Box<dyn std::error::Error>> {
    Ok(ChatMessage {
        seq: ChatSeq(1),
        author: MemberId(author),
        author_name: DisplayName::parse(name)?,
        text: ChatText::parse(text)?,
        sent_at: ServerInstant(50_000),
    })
}

#[tokio::test]
async fn ua_others_chat_is_shown_over_the_video() -> TestResult {
    let mut fx = synced().await?;
    let input = ClientInput::Server(ServerEvent::Chat(chat_from(1, "Ana", "hi")?));
    fx.session.handle(input).await?;
    assert_eq!(
        fx.player.shown(),
        vec![("Ana: hi".to_owned(), CHAT_OVERLAY)]
    );
    Ok(())
}

#[tokio::test]
async fn ub_own_chat_is_not_shown() -> TestResult {
    let mut fx = synced().await?;
    let input = ClientInput::Server(ServerEvent::Chat(chat_from(2, "Bo", "hi")?));
    let notice = fx.session.handle(input).await?;
    assert!(matches!(notice, Some(Notice::Chat(_))));
    assert_eq!(fx.player.shown().len(), 0);
    Ok(())
}

#[tokio::test]
async fn uc_stale_chat_is_not_shown_again() -> TestResult {
    let mut fx = synced().await?;
    let input = ClientInput::Server(ServerEvent::Chat(chat_from(1, "Ana", "hi")?));
    fx.session.handle(input.clone()).await?;
    fx.session.handle(input).await?;
    assert_eq!(fx.player.shown().len(), 1);
    Ok(())
}

#[tokio::test]
async fn ud_long_chat_is_cut_by_chars() -> TestResult {
    let mut fx = synced().await?;
    let long = "é".repeat(250);
    let input = ClientInput::Server(ServerEvent::Chat(chat_from(1, "Ana", &long)?));
    fx.session.handle(input).await?;
    let expected = format!("Ana: {}…", "é".repeat(CHAT_OVERLAY_MAX_CHARS));
    assert_eq!(fx.player.shown(), vec![(expected, CHAT_OVERLAY)]);
    Ok(())
}

#[tokio::test]
async fn ue_overlay_exit_closes_the_player() -> TestResult {
    let mut fx = synced().await?;
    fx.player.exit();
    let input = ClientInput::Server(ServerEvent::Chat(chat_from(1, "Ana", "hi")?));
    assert_eq!(fx.session.handle(input).await?, Some(Notice::PlayerClosed));
    assert!(!fx.session.has_player());
    Ok(())
}

#[tokio::test]
async fn uf_failed_overlay_does_not_end_the_session() -> TestResult {
    let mut fx = synced().await?;
    fx.player.fail_show_text();
    let message = chat_from(1, "Ana", "hi")?;
    let input = ClientInput::Server(ServerEvent::Chat(message.clone()));
    assert_eq!(fx.session.handle(input).await?, Some(Notice::Chat(message)));
    Ok(())
}

#[tokio::test]
async fn ug_markup_is_stripped_over_the_video() -> TestResult {
    let mut fx = synced().await?;
    let input = ClientInput::Server(ServerEvent::Chat(chat_from(1, "Ana", "**hi** `x`")?));
    fx.session.handle(input).await?;
    assert_eq!(
        fx.player.shown(),
        vec![("Ana: hi x".to_owned(), CHAT_OVERLAY)]
    );
    Ok(())
}

async fn lost(fx: &mut Fx) -> TestResult {
    let notice = fx
        .session
        .handle(ClientInput::Server(ServerEvent::ConnectionLost))
        .await?;
    assert_eq!(notice, Some(Notice::ConnectionLost));
    assert!(!fx.session.is_online());
    Ok(())
}

fn rejoined(parts: RoomViewParts) -> ClientInput {
    ClientInput::Server(ServerEvent::Rejoined(parts))
}

#[tokio::test]
async fn v_offline_requests_are_not_sent() -> TestResult {
    let mut fx = synced().await?;
    lost(&mut fx).await?;
    let notice = fx
        .session
        .handle(ClientInput::Request(PlaybackIntent::Play))
        .await?;
    assert_eq!(notice, Some(Notice::NotConnected));
    let notice = fx
        .session
        .handle(ClientInput::Chat(ChatText::parse("hi")?))
        .await?;
    assert_eq!(notice, Some(Notice::NotConnected));
    let notice = fx.session.handle(ClientInput::SelectMedia(None)).await?;
    assert_eq!(notice, Some(Notice::NotConnected));
    assert_eq!(fx.gateway.calls(), vec![]);
    Ok(())
}

#[tokio::test]
async fn w_offline_tick_neither_pings_nor_corrects() -> TestResult {
    let mut fx = synced().await?;
    lost(&mut fx).await?;
    fx.player.set_status(status(0, false));
    fx.clock.set(LocalInstant(1_200 + PING_INTERVAL.0 + 1));
    fx.session.handle(ClientInput::Tick).await?;
    assert_eq!(fx.gateway.calls(), vec![]);
    assert_eq!(fx.player.commands(), vec![]);
    Ok(())
}

#[tokio::test]
async fn x_offline_user_action_sends_nothing() -> TestResult {
    let mut fx = synced().await?;
    lost(&mut fx).await?;
    fx.session
        .handle(ClientInput::Player(PlayerEvent::Paused))
        .await?;
    assert_eq!(fx.gateway.calls(), vec![]);
    Ok(())
}

#[tokio::test]
async fn y_losing_while_paused_sends_no_player_command() -> TestResult {
    let mut fx = synced().await?;
    lost(&mut fx).await?;
    assert_eq!(fx.player.commands(), vec![]);
    Ok(())
}

#[tokio::test]
async fn z_losing_while_playing_pauses_the_player_once() -> TestResult {
    let mut fx = synced().await?;
    fx.player.set_status(status(500, false));
    lost(&mut fx).await?;
    assert_eq!(fx.player.commands(), vec![PlayerCommand::Pause]);
    // The pause's echo is used up, not sent as an intent.
    fx.session
        .handle(ClientInput::Player(PlayerEvent::Paused))
        .await?;
    assert_eq!(fx.gateway.calls(), vec![]);
    Ok(())
}

#[tokio::test]
async fn za_rejoined_snapshot_is_followed_after_the_echo_window() -> TestResult {
    let mut fx = synced().await?;
    fx.player.set_status(status(500, false));
    lost(&mut fx).await?;
    let _ = fx.player.take_commands();
    let mut new = parts()?;
    new.revision = Revision(8);
    new.active = Some(ActiveMedia::new(
        fp("film")?,
        PlaybackState::paused(Millis(7_000), Millis(FILM_MS))?,
    ));
    assert_eq!(
        fx.session.handle(rejoined(new)).await?,
        Some(Notice::Rejoined)
    );
    assert!(fx.session.is_online());
    assert_eq!(fx.session.view().revision(), Revision(8));
    fx.player.set_status(status(500, true));
    fx.clock.set(LocalInstant(1_200 + ECHO_WINDOW.0 + 1));
    fx.session.handle(ClientInput::Tick).await?;
    assert_eq!(
        fx.player.commands(),
        vec![PlayerCommand::Seek(Millis(7_000))]
    );
    Ok(())
}

#[tokio::test]
async fn zb_rejoined_with_another_item_is_a_mismatch() -> TestResult {
    let mut fx = synced().await?;
    lost(&mut fx).await?;
    let mut new = parts()?;
    new.active = Some(ActiveMedia::new(
        fp("other")?,
        PlaybackState::paused(Millis(0), Millis(3_000_000))?,
    ));
    assert_eq!(
        fx.session.handle(rejoined(new)).await?,
        Some(Notice::MediaMismatch {
            active: fp("other")?
        })
    );
    assert!(!fx.session.has_player());
    Ok(())
}

#[tokio::test]
async fn zc_presence_updates_are_notices() -> TestResult {
    let mut fx = synced().await?;
    let ana = member(1, "Ana")?;
    let drop = update(RoomUpdate::MemberDisconnected {
        member: MemberId(1),
        revision: Revision(5),
    });
    assert_eq!(
        fx.session.handle(drop).await?,
        Some(Notice::MemberDropped {
            member: ana.clone()
        })
    );
    assert!(!fx.session.view().is_connected(MemberId(1)));
    let back = update(RoomUpdate::MemberReconnected {
        member: MemberId(1),
        revision: Revision(6),
    });
    assert_eq!(
        fx.session.handle(back).await?,
        Some(Notice::MemberBack { member: ana })
    );
    assert!(fx.session.view().is_connected(MemberId(1)));
    Ok(())
}

#[tokio::test]
async fn zd_rejoined_resets_pending_requests() -> TestResult {
    let mut fx = synced().await?;
    fx.session
        .handle(ClientInput::Request(PlaybackIntent::Play))
        .await?;
    lost(&mut fx).await?;
    fx.player.set_status(status(0, false));
    let _ = fx.player.take_commands();
    fx.session.handle(rejoined(parts()?)).await?;
    // The lost request no longer blocks correction: the paused room pauses the player.
    assert_eq!(fx.player.commands(), vec![PlayerCommand::Pause]);
    Ok(())
}

#[tokio::test]
async fn ze_rejoined_sends_a_ping_burst() -> TestResult {
    let mut fx = synced().await?;
    lost(&mut fx).await?;
    fx.session.handle(rejoined(parts()?)).await?;
    assert_eq!(
        fx.gateway.calls(),
        vec![GatewayCall::Ping(LocalInstant(1_200)); INITIAL_PINGS]
    );
    Ok(())
}

fn paused_new() -> Result<ClientInput, Box<dyn std::error::Error>> {
    playback_changed("new", PlaybackState::paused(Millis(0), Millis(FILM_MS))?, 6)
}

#[tokio::test]
async fn zf_host_share_without_a_player_waits_for_one() -> TestResult {
    let mut fx = bare(parts_as(1)?, new_file_fingerprinter()?).await?;
    let _ = fx.gateway.take_calls();
    assert_eq!(fx.session.handle(share_new()?).await?, None);
    assert_eq!(fx.gateway.calls(), vec![]);
    assert!(fx.session.wants_player());
    Ok(())
}

#[tokio::test]
async fn zg_attaching_finishes_the_share() -> TestResult {
    let mut fx = bare(parts_as(1)?, new_file_fingerprinter()?).await?;
    let _ = fx.gateway.take_calls();
    fx.session.handle(share_new()?).await?;
    let player = Arc::new(FakePlayer::new(Millis(7_000)));
    assert_eq!(fx.session.attach_player(player.clone()).await?, None);
    assert_eq!(
        fx.gateway.calls(),
        vec![
            GatewayCall::AddMedia(item("new", "New", 7_000)?),
            GatewayCall::SelectMedia(Some(fp("new")?)),
        ]
    );
    assert_eq!(player.loaded(), vec![PathBuf::from("new.mkv")]);
    assert!(!fx.session.wants_player());
    Ok(())
}

#[tokio::test]
async fn zh_resharing_a_listed_file_only_selects_it() -> TestResult {
    let mut fx = bare(parts_as(1)?, new_file_fingerprinter()?).await?;
    let _ = fx.gateway.take_calls();
    let share = ClientInput::Share {
        file: "film.mkv".into(),
        title: MediaTitle::parse("Film")?,
    };
    assert_eq!(fx.session.handle(share).await?, None);
    assert_eq!(
        fx.gateway.calls(),
        vec![GatewayCall::SelectMedia(Some(fp("film")?))]
    );
    assert!(fx.session.wants_player());
    Ok(())
}

#[tokio::test]
async fn zi_sharing_with_a_player_open_reuses_it() -> TestResult {
    let mut fx = with_player(parts_as(1)?, new_file_fingerprinter()?).await?;
    let _ = fx.gateway.take_calls();
    assert_eq!(fx.session.handle(share_new()?).await?, None);
    assert_eq!(
        fx.player.loaded(),
        vec![PathBuf::from("film.mkv"), PathBuf::from("new.mkv")]
    );
    assert_eq!(
        fx.gateway.calls(),
        vec![
            GatewayCall::AddMedia(item("new", "New", FILM_MS)?),
            GatewayCall::SelectMedia(Some(fp("new")?)),
        ]
    );
    assert!(fx.session.has_player());
    assert!(!fx.session.wants_player());

    let added = update(RoomUpdate::MediaAdded {
        item: item("new", "New", FILM_MS)?,
        revision: Revision(5),
    });
    assert_eq!(fx.session.handle(added).await?, None);
    assert_eq!(fx.session.handle(paused_new()?).await?, None);
    assert_eq!(fx.player.loaded().len(), 2);
    assert!(fx.session.has_player());
    Ok(())
}

#[tokio::test]
async fn zj_a_guest_cannot_share() -> TestResult {
    let mut fx = bare(parts()?, new_file_fingerprinter()?).await?;
    let _ = fx.gateway.take_calls();
    let notice = fx.session.handle(share_new()?).await?;
    assert!(matches!(
        notice,
        Some(Notice::Rejected(Rejection {
            reason: RejectReason::NotHost,
            ..
        }))
    ));
    assert_eq!(fx.gateway.calls(), vec![]);
    Ok(())
}

#[tokio::test]
async fn zk_picking_a_matching_copy_wants_a_player() -> TestResult {
    let mut fx = bare(parts()?, FixedFingerprinter::new(fp("film")?)).await?;
    let notice = fx
        .session
        .handle(ClientInput::PickCopy("film.mkv".into()))
        .await?;
    assert_eq!(notice, None);
    assert!(fx.session.wants_player());
    fx.clock.set(LocalInstant(1_200));
    fx.session.handle(pong(1_000, 50_120)).await?;
    fx.session.attach_player(fx.player.clone()).await?;
    let _ = fx.player.take_commands();
    fx.clock.set(LocalInstant(10_980));
    fx.session.handle(play(5)?).await?;
    assert_eq!(
        fx.player.commands(),
        vec![PlayerCommand::Seek(Millis(10_000)), PlayerCommand::Resume]
    );
    Ok(())
}

#[tokio::test]
async fn zl_picking_another_file_is_a_mismatch() -> TestResult {
    let fingerprinter = FixedFingerprinter::new(fp("film")?).with("other.mkv", fp("other")?);
    let mut fx = bare(parts()?, fingerprinter).await?;
    let notice = fx
        .session
        .handle(ClientInput::PickCopy("other.mkv".into()))
        .await?;
    assert_eq!(
        notice,
        Some(Notice::MediaMismatch {
            active: fp("film")?
        })
    );
    assert!(!fx.session.wants_player());
    Ok(())
}

#[tokio::test]
async fn zm_a_copy_waits_for_an_active_item() -> TestResult {
    let mut room = parts()?;
    room.active = None;
    let mut fx = bare(room, FixedFingerprinter::new(fp("film")?)).await?;
    let notice = fx
        .session
        .handle(ClientInput::PickCopy("film.mkv".into()))
        .await?;
    assert_eq!(notice, None);
    assert!(!fx.session.wants_player());
    let film = playback_changed(
        "film",
        PlaybackState::paused(Millis(0), Millis(FILM_MS))?,
        5,
    )?;
    assert_eq!(fx.session.handle(film).await?, None);
    assert!(fx.session.wants_player());
    Ok(())
}

/// Synced, the room playing, the player open; then the user closes the player.
async fn closed_while_playing() -> Result<Fx, Box<dyn std::error::Error>> {
    let mut fx = synced().await?;
    fx.session.handle(play(5)?).await?;
    let notice = fx.session.handle(ClientInput::PlayerExited).await?;
    assert_eq!(notice, Some(Notice::PlayerClosed));
    Ok(fx)
}

#[tokio::test]
async fn zn_closing_the_player_pauses_a_playing_room() -> TestResult {
    let mut fx = closed_while_playing().await?;
    assert_eq!(
        fx.gateway.calls().last(),
        Some(&GatewayCall::Intent(PlaybackIntent::Pause))
    );
    assert!(!fx.session.has_player());
    assert!(!fx.session.wants_player());
    assert_eq!(fx.session.handle(ClientInput::OpenPlayer).await?, None);
    assert!(fx.session.wants_player());
    Ok(())
}

#[tokio::test]
async fn zo_closing_the_player_of_a_paused_room_sends_nothing() -> TestResult {
    let mut fx = synced().await?;
    let notice = fx.session.handle(ClientInput::PlayerExited).await?;
    assert_eq!(notice, Some(Notice::PlayerClosed));
    assert_eq!(intents(&fx), vec![]);
    Ok(())
}

#[tokio::test]
async fn zp_a_second_exit_is_stale() -> TestResult {
    let mut fx = closed_while_playing().await?;
    let _ = fx.gateway.take_calls();
    assert_eq!(fx.session.handle(ClientInput::PlayerExited).await?, None);
    assert_eq!(fx.gateway.calls(), vec![]);
    Ok(())
}

#[tokio::test]
async fn zq_a_new_active_item_clears_the_dismissal() -> TestResult {
    let mut fx = closed_while_playing().await?;
    let other = playback_changed(
        "other",
        PlaybackState::paused(Millis(0), Millis(3_000_000))?,
        6,
    )?;
    assert_eq!(
        fx.session.handle(other).await?,
        Some(Notice::MediaMismatch {
            active: fp("other")?
        })
    );
    let film = playback_changed(
        "film",
        PlaybackState::paused(Millis(0), Millis(FILM_MS))?,
        7,
    )?;
    assert_eq!(fx.session.handle(film).await?, None);
    assert!(fx.session.wants_player());
    Ok(())
}

#[tokio::test]
async fn zr_a_load_failure_forgets_the_copy() -> TestResult {
    let mut fx = bare(parts()?, FixedFingerprinter::new(fp("film")?)).await?;
    fx.session
        .handle(ClientInput::PickCopy("film.mkv".into()))
        .await?;
    fx.player.fail_load();
    let notice = fx.session.attach_player(fx.player.clone()).await?;
    assert_eq!(
        notice,
        Some(Notice::CannotWatch(WatchError::Player(
            PlayerError::Failed("load".to_owned())
        )))
    );
    assert!(!fx.session.has_player());
    assert!(!fx.session.wants_player());
    assert_eq!(fx.session.local_media(), None);
    Ok(())
}

#[tokio::test]
async fn zs_a_failed_launch_stops_asking_until_reopened() -> TestResult {
    let mut fx = bare(parts()?, FixedFingerprinter::new(fp("film")?)).await?;
    fx.session
        .handle(ClientInput::PickCopy("film.mkv".into()))
        .await?;
    assert!(fx.session.wants_player());
    let notice = fx
        .session
        .player_failed(PlayerError::Failed("no mpv".to_owned()));
    assert!(matches!(notice, Notice::CannotWatch(WatchError::Player(_))));
    assert!(!fx.session.wants_player());
    fx.session.handle(ClientInput::OpenPlayer).await?;
    assert!(fx.session.wants_player());
    Ok(())
}

#[tokio::test]
async fn zt_sharing_offline_is_not_connected() -> TestResult {
    let mut fx = bare(parts_as(1)?, new_file_fingerprinter()?).await?;
    lost(&mut fx).await?;
    let _ = fx.gateway.take_calls();
    assert_eq!(
        fx.session.handle(share_new()?).await?,
        Some(Notice::NotConnected)
    );
    assert_eq!(fx.gateway.calls(), vec![]);
    Ok(())
}

#[tokio::test]
async fn zu_a_zero_duration_share_is_a_notice() -> TestResult {
    let mut fx = bare(parts_as(1)?, new_file_fingerprinter()?).await?;
    let _ = fx.gateway.take_calls();
    fx.session.handle(share_new()?).await?;
    let notice = fx
        .session
        .attach_player(Arc::new(FakePlayer::new(Millis(0))))
        .await?;
    assert_eq!(
        notice,
        Some(Notice::CannotWatch(WatchError::Media(
            MediaError::ZeroDuration
        )))
    );
    assert_eq!(fx.gateway.calls(), vec![]);
    assert!(!fx.session.has_player());
    assert!(!fx.session.wants_player());
    Ok(())
}

#[tokio::test]
async fn zv_an_exited_player_is_noticed_on_the_next_tick() -> TestResult {
    let mut fx = synced().await?;
    fx.player.exit();
    assert_eq!(
        fx.session.handle(ClientInput::Tick).await?,
        Some(Notice::PlayerClosed)
    );
    assert!(!fx.session.has_player());
    Ok(())
}
