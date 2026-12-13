//! The player against a real mpv (headless). Tests skip with a printed reason
//! when mpv is not installed.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers outside #[test] fns; a panic is the failure report"
)]

use adapter_player_mpv::{MpvConfig, MpvPlayer, StartError};
use app::client::ports::{MediaPlayer, PlayerError};
use domain::drift::PlayerStatus;
use domain::echo::{PlayerCommand, PlayerEvent};
use domain::time::Millis;
use std::ffi::OsString;
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::mpsc::{self, error::TryRecvError};
use tokio::time::{sleep, timeout};

const MILLIS_END: Millis = Millis(9_960);
const WAIT: Duration = Duration::from_secs(5);

fn mpv_installed() -> bool {
    std::process::Command::new("mpv")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

macro_rules! require_mpv {
    () => {
        if !mpv_installed() {
            eprintln!("skipping: mpv is not installed");
            return;
        }
    };
}

fn clip() -> &'static Path {
    static CLIP: OnceLock<PathBuf> = OnceLock::new();
    CLIP.get_or_init(|| {
        let target = std::env::temp_dir().join("cowatcher-mpv-test-clip-v1.mkv");
        if !target.exists() {
            let tmp = std::env::temp_dir().join(format!(
                "cowatcher-mpv-test-clip-{}.mkv",
                std::process::id()
            ));
            let status = std::process::Command::new("mpv")
                .args([
                    "--no-config",
                    "av://lavfi:testsrc=duration=10:size=160x120:rate=25",
                ])
                .arg(format!("--o={}", tmp.display()))
                .args(["--of=matroska", "--ovc=mpeg4", "--ovcopts=g=250"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
            fs::rename(&tmp, &target).unwrap();
        }
        target
    })
}

fn config(name: &str) -> (MpvConfig, PathBuf) {
    let socket = std::env::temp_dir().join(format!(
        "cowatcher-mpv-test-{}-{name}.sock",
        std::process::id()
    ));
    let config = MpvConfig {
        extra_args: ["--no-config", "--vo=null", "--ao=null"]
            .map(OsString::from)
            .to_vec(),
        socket_path: Some(socket.clone()),
        ..MpvConfig::default()
    };
    (config, socket)
}

async fn within<T>(future: impl Future<Output = T>) -> T {
    timeout(WAIT, future).await.expect("timed out")
}

async fn start(config: &MpvConfig) -> (MpvPlayer, mpsc::Receiver<PlayerEvent>) {
    within(MpvPlayer::start(config)).await.unwrap()
}

async fn next_event(events: &mut mpsc::Receiver<PlayerEvent>) -> Option<PlayerEvent> {
    within(events.recv()).await
}

async fn settled(player: &MpvPlayer) -> PlayerStatus {
    within(async {
        loop {
            let status = player.status().await.unwrap();
            if !status.seeking {
                return status;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
}

async fn shutdown(player: MpvPlayer, mut events: mpsc::Receiver<PlayerEvent>, socket: &Path) {
    drop(player);
    while next_event(&mut events).await.is_some() {}
    assert!(!socket.exists());
}

#[tokio::test]
async fn start_reports_a_missing_program() {
    let config = MpvConfig {
        program: PathBuf::from("/nonexistent/cowatcher-no-mpv"),
        ..MpvConfig::default()
    };
    let result = within(MpvPlayer::start(&config)).await;
    let Err(StartError::Spawn(e)) = result else {
        panic!("expected Spawn, got {:?}", result.err());
    };
    assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
}

#[tokio::test]
async fn start_reports_mpv_exiting() {
    require_mpv!();
    let (mut config, socket) = config("exiting");
    config.extra_args.push(OsString::from("--bogus-option"));
    let result = within(MpvPlayer::start(&config)).await;
    let Err(StartError::Exited(status)) = result else {
        panic!("expected Exited, got {:?}", result.err());
    };
    assert_eq!(status.code(), Some(1));
    assert!(!socket.exists());
}

#[tokio::test]
async fn load_opens_paused_at_the_start() {
    require_mpv!();
    let (config, socket) = config("load");
    let (player, mut events) = start(&config).await;
    assert_eq!(within(player.load(clip())).await, Ok(MILLIS_END));
    assert_eq!(
        settled(&player).await,
        PlayerStatus {
            position: Millis(0),
            paused: true,
            seeking: false
        }
    );
    assert_eq!(events.try_recv(), Err(TryRecvError::Empty));
    shutdown(player, events, &socket).await;
}

#[tokio::test]
async fn load_reports_a_missing_file() {
    require_mpv!();
    let (config, socket) = config("missing");
    let (player, events) = start(&config).await;
    let missing = std::env::temp_dir().join("cowatcher-mpv-test-missing.mkv");
    let Err(PlayerError::Failed(m)) = within(player.load(&missing)).await else {
        panic!("expected Failed");
    };
    assert!(m.contains("loading failed"), "message: {m}");
    assert_eq!(within(player.load(clip())).await, Ok(MILLIS_END));
    shutdown(player, events, &socket).await;
}

#[tokio::test]
async fn show_text_is_accepted() {
    require_mpv!();
    let (config, socket) = config("show-text");
    let (player, events) = start(&config).await;
    within(player.load(clip())).await.unwrap();
    assert_eq!(
        within(player.show_text("Ana: ${path}", Millis(1_000))).await,
        Ok(())
    );
    shutdown(player, events, &socket).await;
}

#[tokio::test]
async fn seek_is_exact_and_reported() {
    require_mpv!();
    let (config, socket) = config("seek");
    let (player, mut events) = start(&config).await;
    within(player.load(clip())).await.unwrap();
    settled(&player).await;
    within(player.command(PlayerCommand::Seek(Millis(6_400))))
        .await
        .unwrap();
    assert_eq!(
        next_event(&mut events).await,
        Some(PlayerEvent::Seeked { to: Millis(6_400) })
    );
    assert_eq!(
        settled(&player).await,
        PlayerStatus {
            position: Millis(6_400),
            paused: true,
            seeking: false
        }
    );
    shutdown(player, events, &socket).await;
}

#[tokio::test]
async fn pause_and_resume_are_reported() {
    require_mpv!();
    let (config, socket) = config("pause");
    let (player, mut events) = start(&config).await;
    within(player.load(clip())).await.unwrap();
    settled(&player).await;
    within(player.command(PlayerCommand::Resume)).await.unwrap();
    assert_eq!(next_event(&mut events).await, Some(PlayerEvent::Resumed));
    sleep(Duration::from_millis(300)).await;
    let status = within(player.status()).await.unwrap();
    assert!(!status.paused);
    assert!(
        status.position > Millis(0),
        "position: {:?}",
        status.position
    );
    within(player.command(PlayerCommand::Pause)).await.unwrap();
    assert_eq!(next_event(&mut events).await, Some(PlayerEvent::Paused));
    within(player.command(PlayerCommand::Pause)).await.unwrap();
    sleep(Duration::from_millis(300)).await;
    assert_eq!(events.try_recv(), Err(TryRecvError::Empty));
    shutdown(player, events, &socket).await;
}

#[tokio::test]
async fn playing_to_the_end_pauses_there() {
    require_mpv!();
    let (config, socket) = config("end");
    let (player, mut events) = start(&config).await;
    within(player.load(clip())).await.unwrap();
    settled(&player).await;
    within(player.command(PlayerCommand::Seek(Millis(9_480))))
        .await
        .unwrap();
    assert_eq!(
        next_event(&mut events).await,
        Some(PlayerEvent::Seeked { to: Millis(9_480) })
    );
    within(player.command(PlayerCommand::Resume)).await.unwrap();
    assert_eq!(next_event(&mut events).await, Some(PlayerEvent::Resumed));
    assert_eq!(next_event(&mut events).await, Some(PlayerEvent::Paused));
    assert_eq!(
        settled(&player).await,
        PlayerStatus {
            position: MILLIS_END,
            paused: true,
            seeking: false
        }
    );
    shutdown(player, events, &socket).await;
}

#[tokio::test]
async fn mpv_exiting_ends_the_events() {
    require_mpv!();
    let (mut config, socket) = config("exit");
    config.extra_args.push(OsString::from("--idle=once"));
    config.extra_args.push(OsString::from("--keep-open=no"));
    let (player, mut events) = start(&config).await;
    within(player.load(clip())).await.unwrap();
    settled(&player).await;
    within(player.command(PlayerCommand::Seek(Millis(9_480))))
        .await
        .unwrap();
    assert_eq!(
        next_event(&mut events).await,
        Some(PlayerEvent::Seeked { to: Millis(9_480) })
    );
    within(player.command(PlayerCommand::Resume)).await.unwrap();
    assert_eq!(next_event(&mut events).await, Some(PlayerEvent::Resumed));
    assert_eq!(next_event(&mut events).await, None);
    assert_eq!(within(player.status()).await, Err(PlayerError::Exited));
    assert!(!socket.exists());
}
