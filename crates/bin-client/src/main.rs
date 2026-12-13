//! `cowatcher-client`: watch a file with others. Creates a room (and
//! prints its code), or joins one with `--join CODE`. Playback is
//! controlled in the mpv window; chat is typed here.

mod clock;
mod event_loop;

use adapter_fingerprint::SampledFingerprinter;
use adapter_player_mpv::{MpvConfig, MpvPlayer};
use adapter_ws_client::WsGateway;
use anyhow::Context;
use app::client::ports::{MediaPlayer, ServerEvent, SessionGateway};
use app::client::session::{ClientSession, CreateRequest, JoinRequest};
use clap::Parser;
use clock::MonotonicLocalClock;
use domain::echo::PlayerEvent;
use domain::ids::RoomCode;
use domain::media::MediaTitle;
use domain::member::DisplayName;
use event_loop::Ending;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::mpsc;
use tracing_subscriber::EnvFilter;

/// `--server`'s default: `COWATCHER_SERVER` at build time, else localhost.
const DEFAULT_SERVER: &str = match option_env!("COWATCHER_SERVER") {
    Some(url) => url,
    None => "ws://127.0.0.1:7878/ws",
};
/// `--passphrase`'s default: `COWATCHER_PASSPHRASE` at build time, if set.
const DEFAULT_PASSPHRASE: Option<&str> = option_env!("COWATCHER_PASSPHRASE");

/// Watch a video together: without --join, creates a room and prints its code.
#[derive(Parser, Debug)]
#[command(name = "cowatcher-client")]
struct Args {
    /// The server's WebSocket URL.
    #[arg(long, env = "COWATCHER_SERVER", default_value = DEFAULT_SERVER)]
    server: String,
    /// The server's passphrase, if it has one.
    #[arg(
        long,
        env = "COWATCHER_PASSPHRASE",
        default_value = DEFAULT_PASSPHRASE,
        hide_env_values = true,
        hide_default_value = true
    )]
    passphrase: Option<String>,
    /// Your name in the room.
    #[arg(long, env = "COWATCHER_NAME")]
    name: String,
    /// The media file to watch.
    #[arg(long)]
    file: PathBuf,
    /// Join this room instead of creating one.
    #[arg(long, value_name = "CODE")]
    join: Option<String>,
    /// An extra mpv option (repeatable), e.g. --mpv-arg=--fs.
    #[arg(long = "mpv-arg", value_name = "ARG", allow_hyphen_values = true)]
    mpv_options: Vec<OsString>,
}

enum Mode {
    Create(CreateRequest),
    Join(JoinRequest),
}

/// Parses the arguments into a room request. Reads no files.
fn mode(args: &Args) -> anyhow::Result<Mode> {
    let name = DisplayName::parse(&args.name).context("invalid --name")?;
    match &args.join {
        Some(code) => {
            let code = RoomCode::parse(code).context("invalid room code")?;
            Ok(Mode::Join(JoinRequest {
                code,
                name,
                file: args.file.clone(),
            }))
        }
        None => Ok(Mode::Create(CreateRequest {
            name,
            title: title_for(&args.file)?,
            file: args.file.clone(),
        })),
    }
}

/// The file stem, cut to the longest title the domain accepts.
fn title_for(file: &Path) -> anyhow::Result<MediaTitle> {
    let stem = file
        .file_stem()
        .ok_or_else(|| anyhow::anyhow!("--file has no file name"))?
        .to_string_lossy();
    let cut = stem.chars().take(MediaTitle::MAX_CHARS).collect::<String>();
    MediaTitle::parse(&cut).context("cannot make a title from the file name")
}

/// The mpv to start: `mpv` (`mpv.exe` on Windows) in `exe_dir`, the client's
/// own folder, where the Windows zip ships it; otherwise `mpv` on `PATH`.
fn mpv_program(exe_dir: Option<&Path>) -> PathBuf {
    let bundled = format!("mpv{}", std::env::consts::EXE_SUFFIX);
    exe_dir
        .map(|dir| dir.join(bundled))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from("mpv"))
}

/// How many typed lines may wait for the loop.
const CHAT_BUFFER: usize = 16;

/// Lines typed on stdin, read on a dedicated thread: tokio's stdin can't
/// cancel a pending read, which would hold up shutdown until Enter. The
/// thread is never joined; the process exits around it. The channel ends
/// at EOF or on a read error (invalid UTF-8).
fn stdin_lines() -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel(CHAT_BUFFER);
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else { break };
            if tx.blocking_send(line).is_err() {
                break;
            }
        }
    });
    rx
}

/// How often the loop ticks (pings and drift correction); the session wants about 1 s.
const TICK: Duration = Duration::from_secs(1);
/// Longer than the mpv adapter's 2 s quit timeout, so mpv is reaped and its socket removed.
const PLAYER_EXIT_WAIT: Duration = Duration::from_secs(3);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();
    let args = Args::parse();
    let mode = mode(&args)?;
    anyhow::ensure!(args.file.is_file(), "{} is not a file", args.file.display());

    let passphrase = args.passphrase.as_deref().filter(|p| !p.is_empty());
    let (gateway, mut server_events) = WsGateway::connect(&args.server, passphrase)
        .await
        .with_context(|| format!("connecting to {}", args.server))?;
    let exe = std::env::current_exe().ok();
    let config = MpvConfig {
        program: mpv_program(exe.as_deref().and_then(Path::parent)),
        extra_args: args.mpv_options,
        ..MpvConfig::default()
    };
    tracing::debug!(program = %config.program.display(), "starting mpv");
    let (player, mut player_events) = MpvPlayer::start(&config).await.context("starting mpv")?;

    let result = watch(
        mode,
        gateway,
        player,
        &mut server_events,
        &mut player_events,
    )
    .await;
    // `watch` has dropped the player by now (on every path): let mpv quit and the socket go.
    let _ = tokio::time::timeout(PLAYER_EXIT_WAIT, async {
        while player_events.recv().await.is_some() {}
    })
    .await;
    result
}

/// Runs one session to its end. Owns the gateway and player, so both are
/// dropped when it returns, on success and on error.
async fn watch<G, P>(
    mode: Mode,
    gateway: G,
    player: P,
    server_events: &mut mpsc::Receiver<ServerEvent>,
    player_events: &mut mpsc::Receiver<PlayerEvent>,
) -> anyhow::Result<()>
where
    G: SessionGateway + Sync,
    P: MediaPlayer + Sync,
{
    let clock = MonotonicLocalClock::new();
    let mut session = match mode {
        Mode::Create(request) => {
            let session =
                ClientSession::create(gateway, player, clock, SampledFingerprinter, request)
                    .await
                    .context("creating the room")?;
            println!("Room code: {}", session.view().code());
            session
        }
        Mode::Join(request) => {
            let session =
                ClientSession::join(gateway, player, clock, SampledFingerprinter, request)
                    .await
                    .context("joining the room")?;
            println!("Joined room {}", session.view().code());
            if !session.active_is_local() {
                tracing::warn!(
                    "your file doesn't match the room's active item; your player is held paused"
                );
            }
            session
        }
    };
    let names: Vec<String> = session
        .view()
        .members()
        .iter()
        .map(|member| member.name.to_string())
        .collect();
    tracing::info!("in the room with: {}", names.join(", "));
    for message in session.view().chat() {
        event_loop::print_chat(message);
    }
    tracing::info!(
        "control playback in the mpv window (space: play/pause, arrows: seek); type a line and press Enter to chat; Ctrl-C or closing the window leaves"
    );

    let mut chat_lines = stdin_lines();
    let outcome = event_loop::run(
        &mut session,
        server_events,
        player_events,
        &mut chat_lines,
        TICK,
        async {
            let _ = tokio::signal::ctrl_c().await;
        },
    )
    .await;
    session.leave().await;

    match outcome {
        Ok(Ending::PlayerClosed) => tracing::info!("the player was closed; left the room"),
        Ok(Ending::Interrupted) => tracing::info!("left the room"),
        Err(e) => return Err(anyhow::Error::from(e).context("the session ended")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(extra: &[&str]) -> Args {
        let mut argv = vec!["cowatcher-client"];
        argv.extend_from_slice(extra);
        Args::try_parse_from(argv).unwrap()
    }

    #[test]
    fn no_join_creates_with_the_file_stem_as_title() {
        let args = parse(&["--name", "Ana", "--file", "/m/My Film.mkv"]);
        let Mode::Create(request) = mode(&args).unwrap() else {
            panic!("expected Create");
        };
        assert_eq!(request.title, MediaTitle::parse("My Film").unwrap());
        assert_eq!(request.name, DisplayName::parse("Ana").unwrap());
        assert_eq!(request.file, PathBuf::from("/m/My Film.mkv"));
    }

    #[test]
    fn join_parses_the_code() {
        let args = parse(&["--name", "Bo", "--file", "f.mkv", "--join", "k7q-2xm"]);
        let Mode::Join(request) = mode(&args).unwrap() else {
            panic!("expected Join");
        };
        assert_eq!(request.code, RoomCode::parse("K7Q2XM").unwrap());
        assert_eq!(request.code.as_str(), "K7Q2XM");
    }

    #[test]
    fn a_bad_code_is_an_error() {
        let args = parse(&["--name", "Bo", "--file", "f.mkv", "--join", "K7Q2X0"]);
        let Err(e) = mode(&args) else {
            panic!("expected an error");
        };
        assert!(format!("{e:#}").contains("room code"));
    }

    #[test]
    fn a_blank_name_is_an_error() {
        let args = parse(&["--name", "   ", "--file", "f.mkv"]);
        let Err(e) = mode(&args) else {
            panic!("expected an error");
        };
        assert!(format!("{e:#}").contains("--name"));
    }

    #[test]
    fn a_long_multibyte_stem_is_cut_by_characters() {
        let file = format!("/m/{}.mkv", "é".repeat(250));
        let args = parse(&["--name", "Ana", "--file", &file]);
        let Mode::Create(request) = mode(&args).unwrap() else {
            panic!("expected Create");
        };
        assert_eq!(request.title.as_str().chars().count(), 200);
    }

    #[test]
    fn mpv_options_accept_hyphen_values() {
        let args = parse(&[
            "--name",
            "Ana",
            "--file",
            "f.mkv",
            "--mpv-arg=--vo=null",
            "--mpv-arg",
            "--ao=null",
        ]);
        assert_eq!(args.mpv_options, ["--vo=null", "--ao=null"]);
    }

    #[test]
    fn server_defaults_to_the_built_in_url() {
        if std::env::var_os("COWATCHER_SERVER").is_some() {
            return;
        }
        let args = parse(&["--name", "Ana", "--file", "f.mkv"]);
        assert_eq!(args.server, DEFAULT_SERVER);
    }

    #[test]
    fn passphrase_flag_is_read() {
        let args = parse(&["--name", "Ana", "--file", "f.mkv", "--passphrase", "x"]);
        assert_eq!(args.passphrase, Some("x".into()));
    }

    #[test]
    fn passphrase_is_hidden_from_help() {
        let command = Args::command();
        let arg = command
            .get_arguments()
            .find(|arg| arg.get_id() == "passphrase")
            .unwrap();
        assert!(arg.is_hide_env_values_set());
        assert!(arg.is_hide_default_value_set());
    }

    /// A fresh empty directory for one test.
    fn temp_dir(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cowatcher-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn mpv_name() -> String {
        format!("mpv{}", std::env::consts::EXE_SUFFIX)
    }

    #[test]
    fn mpv_next_to_the_client_is_preferred() {
        let dir = temp_dir("mpv_next_to_the_client_is_preferred");
        let bundled = dir.join(mpv_name());
        std::fs::write(&bundled, b"").unwrap();
        assert_eq!(mpv_program(Some(&dir)), bundled);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mpv_falls_back_to_path_when_not_bundled() {
        let dir = temp_dir("mpv_falls_back_to_path_when_not_bundled");
        assert_eq!(mpv_program(Some(&dir)), PathBuf::from("mpv"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mpv_falls_back_to_path_without_an_exe_dir() {
        assert_eq!(mpv_program(None), PathBuf::from("mpv"));
    }

    #[test]
    fn a_directory_named_mpv_is_not_a_program() {
        let dir = temp_dir("a_directory_named_mpv_is_not_a_program");
        std::fs::create_dir(dir.join(mpv_name())).unwrap();
        assert_eq!(mpv_program(Some(&dir)), PathBuf::from("mpv"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
