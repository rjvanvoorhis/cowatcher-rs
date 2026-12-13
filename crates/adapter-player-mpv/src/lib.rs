//! Client-side mpv adapter: implements `app::client::ports::MediaPlayer` over
//! mpv's JSON IPC (a Unix socket on Linux, a named pipe on Windows).
//!
//! The adapter starts mpv itself ([`MpvPlayer::start`]) and talks to it over
//! `--input-ipc-server`. One task owns the socket and the child process.
//!
//! Player events (`PlayerEvent`) come out of the receiver returned by
//! `start`. When mpv exits (the window was closed, or it crashed) or the
//! player is dropped, the receiver yields `None`; the composition root turns
//! that into the client's "player exited" input.

mod connection;
mod ipc;
mod tracker;

use app::client::ports::{MediaPlayer, PlayerError};
use connection::Command;
use domain::drift::PlayerStatus;
use domain::echo::{PlayerCommand, PlayerEvent};
use domain::time::Millis;
use ipc::Reply;
use serde_json::{Value, json};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
#[cfg(unix)]
use tokio::net::UnixStream as IpcStream;
#[cfg(windows)]
use tokio::net::windows::named_pipe::NamedPipeClient as IpcStream;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{sleep, timeout};

/// How long mpv may take to open its IPC socket.
pub const START_TIMEOUT: Duration = Duration::from_secs(10);
/// Player events buffered for the client's loop; beyond it events are dropped (logged).
pub const EVENT_BUFFER: usize = 64;
const COMMAND_BUFFER: usize = 32;
const CONNECT_POLL: Duration = Duration::from_millis(20);
pub(crate) const QUIT_TIMEOUT: Duration = Duration::from_secs(2);
/// Options the adapter relies on; they override the user's config files.
const MPV_ARGS: [&str; 6] = [
    "--idle=yes",           // stay up with no file: `load` comes later
    "--pause",              // start paused
    "--keep-open=yes",      // at the end, stay paused on the last frame instead of going idle
    "--force-window=yes",   // show the window right away
    "--no-terminal",        // no status line or key reading on our terminal
    "--no-resume-playback", // open at the start even if mpv saved a position
];

/// How to start mpv.
///
/// # Examples
///
/// ```
/// use adapter_player_mpv::MpvConfig;
/// use std::path::PathBuf;
///
/// assert_eq!(MpvConfig::default().program, PathBuf::from("mpv"));
/// ```
#[derive(Debug, Clone)]
pub struct MpvConfig {
    /// The mpv executable (default `mpv`, looked up on `PATH`; the client
    /// binary passes a bundled one when present).
    pub program: PathBuf,
    /// Passed after the adapter's own options, so they win (e.g. `--no-config --vo=null` in tests).
    pub extra_args: Vec<OsString>,
    /// The IPC socket path (Unix) or pipe name (Windows, `\\.\pipe\...`);
    /// `None` picks a fresh one.
    pub socket_path: Option<PathBuf>,
}

impl Default for MpvConfig {
    fn default() -> Self {
        MpvConfig {
            program: PathBuf::from("mpv"),
            extra_args: Vec::new(),
            socket_path: None,
        }
    }
}

/// Why `MpvPlayer::start` failed.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("cannot start mpv: {0}")]
    Spawn(std::io::Error),
    #[error("mpv exited during startup ({0})")]
    Exited(std::process::ExitStatus),
    #[error("mpv opened no IPC socket in time")]
    TimedOut,
}

/// A running mpv, driven over its IPC socket. Created by [`MpvPlayer::start`].
/// Dropping it asks mpv to quit.
pub struct MpvPlayer {
    commands: mpsc::Sender<Command>,
}

static NEXT_IPC: AtomicU64 = AtomicU64::new(0);

#[cfg(unix)]
fn default_socket_path() -> PathBuf {
    std::env::temp_dir().join(format!(
        "cowatcher-mpv-{}-{}.sock",
        std::process::id(),
        NEXT_IPC.fetch_add(1, Ordering::Relaxed)
    ))
}

/// A pipe name, not a file: `\\.\pipe\` is the pipe namespace.
#[cfg(windows)]
fn default_socket_path() -> PathBuf {
    PathBuf::from(format!(
        r"\\.\pipe\cowatcher-mpv-{}-{}",
        std::process::id(),
        NEXT_IPC.fetch_add(1, Ordering::Relaxed)
    ))
}

/// mpv leaves its Unix socket file behind; a Windows pipe goes away with mpv.
pub(crate) async fn remove_ipc_file(path: &Path) {
    if cfg!(unix) {
        let _ = tokio::fs::remove_file(path).await;
    }
}

#[cfg(unix)]
async fn open_ipc(path: &Path) -> std::io::Result<IpcStream> {
    IpcStream::connect(path).await
}

/// mpv creates the pipe some time after starting; until then this fails
/// (`NotFound`, or `ERROR_PIPE_BUSY`), and `connect` polls again.
#[cfg(windows)]
#[expect(clippy::unused_async, reason = "same signature as the Unix version")]
async fn open_ipc(path: &Path) -> std::io::Result<IpcStream> {
    tokio::net::windows::named_pipe::ClientOptions::new().open(path)
}

async fn connect(
    socket_path: &Path,
    child: &mut tokio::process::Child,
) -> Result<IpcStream, StartError> {
    loop {
        if let Ok(stream) = open_ipc(socket_path).await {
            return Ok(stream);
        }
        if let Some(status) = child.try_wait().map_err(StartError::Spawn)? {
            return Err(StartError::Exited(status));
        }
        sleep(CONNECT_POLL).await;
    }
}

fn get(property: &str) -> Vec<Value> {
    vec![json!("get_property"), json!(property)]
}

fn unexpected(property: &str, value: &Value) -> PlayerError {
    PlayerError::Failed(format!("unexpected {property} from mpv: {value}"))
}

impl MpvPlayer {
    /// Starts mpv with an IPC socket, connects to it, and starts the socket
    /// task. Returns the player and its events; the receiver ends when mpv
    /// exits or the player is dropped.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// use adapter_player_mpv::{MpvConfig, MpvPlayer};
    /// use app::client::ports::MediaPlayer;
    /// use std::path::Path;
    ///
    /// let (player, mut events) = MpvPlayer::start(&MpvConfig::default()).await?;
    /// let duration = player.load(Path::new("movie.mkv")).await?;
    /// println!("duration {duration}");
    /// let _next = events.recv().await;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`StartError::Spawn`]: the mpv executable could not be started.
    /// - [`StartError::Exited`]: mpv exited before opening its socket (e.g. a bad option).
    /// - [`StartError::TimedOut`]: no socket within [`START_TIMEOUT`].
    pub async fn start(
        config: &MpvConfig,
    ) -> Result<(MpvPlayer, mpsc::Receiver<PlayerEvent>), StartError> {
        let socket_path = config
            .socket_path
            .clone()
            .unwrap_or_else(default_socket_path);
        let mut ipc_arg = OsString::from("--input-ipc-server=");
        ipc_arg.push(&socket_path);
        let mut child = tokio::process::Command::new(&config.program)
            .args(MPV_ARGS)
            .arg(ipc_arg)
            .args(&config.extra_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(StartError::Spawn)?;

        let stream = match timeout(START_TIMEOUT, connect(&socket_path, &mut child)).await {
            Ok(Ok(stream)) => stream,
            Ok(Err(e)) => {
                remove_ipc_file(&socket_path).await;
                return Err(e);
            }
            Err(_) => {
                let _ = child.kill().await;
                remove_ipc_file(&socket_path).await;
                return Err(StartError::TimedOut);
            }
        };

        let (commands_tx, commands_rx) = mpsc::channel(COMMAND_BUFFER);
        let (events_tx, events_rx) = mpsc::channel(EVENT_BUFFER);
        tokio::spawn(connection::run(
            stream,
            child,
            socket_path,
            commands_rx,
            events_tx,
        ));
        Ok((
            MpvPlayer {
                commands: commands_tx,
            },
            events_rx,
        ))
    }

    async fn call(&self, command: Vec<Value>) -> Result<Reply, PlayerError> {
        let (reply, answer) = oneshot::channel();
        self.commands
            .send(Command::Request { command, reply })
            .await
            .map_err(|_| PlayerError::Exited)?;
        answer.await.map_err(|_| PlayerError::Exited)
    }

    async fn request(&self, command: Vec<Value>) -> Result<Value, PlayerError> {
        self.call(command)
            .await?
            .map_err(|e| PlayerError::Failed(format!("mpv: {e}")))
    }
}

impl MediaPlayer for MpvPlayer {
    async fn load(&self, path: &Path) -> Result<Millis, PlayerError> {
        let file = path
            .to_str()
            .ok_or_else(|| PlayerError::Failed(format!("not a UTF-8 path: {}", path.display())))?;
        // Open paused even if someone unpaused the idle window.
        self.request(vec![json!("set_property"), json!("pause"), json!(true)])
            .await?;
        let (reply, loaded) = oneshot::channel();
        self.commands
            .send(Command::Load {
                file: file.to_owned(),
                reply,
            })
            .await
            .map_err(|_| PlayerError::Exited)?;
        loaded.await.map_err(|_| PlayerError::Exited)??;
        let duration = self.request(get("duration")).await?;
        ipc::seconds_to_millis(&duration).ok_or_else(|| unexpected("duration", &duration))
    }

    async fn status(&self) -> Result<PlayerStatus, PlayerError> {
        let paused = self.request(get("pause")).await?;
        let paused = paused
            .as_bool()
            .ok_or_else(|| unexpected("pause", &paused))?;
        let seeking = self.call(get("seeking")).await?;
        let position = self.call(get("time-pos")).await?;
        // Before the first frame, or with nothing loaded, mpv answers "property unavailable":
        // report a seek in progress, which drift correction leaves alone. Not an error.
        let (Ok(seeking), Ok(position)) = (seeking, position) else {
            return Ok(PlayerStatus {
                position: Millis(0),
                paused,
                seeking: true,
            });
        };
        Ok(PlayerStatus {
            position: ipc::seconds_to_millis(&position)
                .ok_or_else(|| unexpected("time-pos", &position))?,
            paused,
            seeking: seeking
                .as_bool()
                .ok_or_else(|| unexpected("seeking", &seeking))?,
        })
    }

    async fn command(&self, command: PlayerCommand) -> Result<(), PlayerError> {
        let request = match command {
            // Always exact: a keyframe seek can land beyond the echo tolerance.
            PlayerCommand::Seek(to) => vec![
                json!("seek"),
                json!(ipc::seek_target(to)),
                json!("absolute+exact"),
            ],
            PlayerCommand::Pause => vec![json!("set_property"), json!("pause"), json!(true)],
            PlayerCommand::Resume => vec![json!("set_property"), json!("pause"), json!(false)],
        };
        self.request(request).await.map(|_| ())
    }

    async fn show_text(&self, text: &str, duration: Millis) -> Result<(), PlayerError> {
        // "raw": never expand ${...} in user-typed text (it could reveal properties such as the file path).
        self.request(vec![
            json!("raw"),
            json!("show-text"),
            json!(text),
            json!(duration.0),
        ])
        .await
        .map(|_| ())
    }
}
