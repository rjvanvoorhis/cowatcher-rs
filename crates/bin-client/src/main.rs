//! `cowatcher-client`: watch a file with others. Creates a room (and
//! prints its code), or joins one with `--join CODE`. Playback is
//! controlled in the mpv window; chat is typed here.

use adapter_player_mpv::MpvConfig;
use anyhow::Context;
use app::client::session::{ClientInput, CreateRequest, JoinRequest, Notice};
use bin_client::event_loop::{self, Ending};
use bin_client::start::{
    DEFAULT_PASSPHRASE, DEFAULT_SERVER, Mode, Running, mpv_program, start, title_for,
    wait_for_player_exit,
};
use clap::Parser;
use domain::chat::{ChatError, ChatMessage, ChatText};
use domain::ids::RoomCode;
use domain::member::DisplayName;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::mpsc;
use tracing_subscriber::EnvFilter;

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

/// How many typed lines may wait for the loop.
const CHAT_BUFFER: usize = 16;

/// Chat lines typed on stdin, parsed here and sent as inputs; read on a
/// dedicated thread: tokio's stdin can't cancel a pending read, which would
/// hold up shutdown until Enter. The thread is never joined; the process
/// exits around it. The channel ends at EOF or on a read error (invalid
/// UTF-8).
fn stdin_inputs() -> mpsc::Receiver<ClientInput> {
    let (tx, rx) = mpsc::channel(CHAT_BUFFER);
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else { break };
            let Some(input) = chat_input(&line) else {
                continue;
            };
            if tx.blocking_send(input).is_err() {
                break;
            }
        }
    });
    rx
}

/// One typed line as a chat input. A bare Enter is skipped silently; any
/// other invalid line is logged and skipped.
fn chat_input(line: &str) -> Option<ClientInput> {
    match ChatText::parse(line) {
        Ok(text) => Some(ClientInput::Chat(text)),
        Err(ChatError::EmptyText) => None,
        Err(e) => {
            tracing::warn!("not sent: {e}");
            None
        }
    }
}

/// Prints one chat message as `Name: text`.
fn print_chat(message: &ChatMessage) {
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

/// How often the loop ticks (pings and drift correction); the session wants about 1 s.
const TICK: Duration = Duration::from_secs(1);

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

    let joining = matches!(mode, Mode::Join(_));
    let passphrase = args.passphrase.as_deref().filter(|p| !p.is_empty());
    let exe = std::env::current_exe().ok();
    let config = MpvConfig {
        program: mpv_program(exe.as_deref().and_then(Path::parent)),
        extra_args: args.mpv_options,
        ..MpvConfig::default()
    };
    let mut running = start(&args.server, passphrase, &config, mode).await?;

    if joining {
        println!("Joined room {}", running.session.view().code());
        if !running.session.active_is_local() {
            tracing::warn!(
                "your file doesn't match the room's active item; your player is held paused"
            );
        }
    } else {
        println!("Room code: {}", running.session.view().code());
    }
    let names: Vec<String> = running
        .session
        .view()
        .members()
        .iter()
        .map(|member| member.name.to_string())
        .collect();
    tracing::info!("in the room with: {}", names.join(", "));
    for message in running.session.view().chat() {
        print_chat(message);
    }
    tracing::info!(
        "control playback in the mpv window (space: play/pause, arrows: seek); type a line and press Enter to chat; Ctrl-C or closing the window leaves"
    );

    let outcome = event_loop::run(
        &mut running.session,
        &mut running.server_events,
        &mut running.player_events,
        &mut stdin_inputs(),
        TICK,
        async {
            let _ = tokio::signal::ctrl_c().await;
        },
        |_, notice| {
            if let Some(notice) = notice {
                report(&notice);
            }
        },
    )
    .await;
    let Running {
        session,
        mut player_events,
        ..
    } = running;
    session.leave().await;

    let result = match outcome {
        Ok(Ending::PlayerClosed) => {
            tracing::info!("the player was closed; left the room");
            Ok(())
        }
        Ok(Ending::Interrupted) => {
            tracing::info!("left the room");
            Ok(())
        }
        Err(e) => Err(anyhow::Error::from(e).context("the session ended")),
    };
    // `leave` consumed the session, dropping the player: let mpv quit and the socket go.
    wait_for_player_exit(&mut player_events).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use domain::media::MediaTitle;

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

    #[test]
    fn a_valid_line_is_a_trimmed_chat_input() {
        assert_eq!(
            chat_input("  hi  "),
            Some(ClientInput::Chat(ChatText::parse("hi").unwrap()))
        );
    }

    #[test]
    fn empty_and_blank_lines_are_skipped() {
        assert_eq!(chat_input(""), None);
        assert_eq!(chat_input("   "), None);
    }

    #[test]
    fn an_over_long_line_is_skipped() {
        assert_eq!(chat_input(&"a".repeat(ChatText::MAX_CHARS + 1)), None);
    }
}
