//! Start-up shared by the client binaries: [`connect`], then [`enter`]
//! (start mpv, create or join a room). [`start`] does both; the window
//! calls them apart so it can remember the connection in between.

use crate::clock::MonotonicLocalClock;
use adapter_fingerprint::SampledFingerprinter;
use adapter_player_mpv::{MpvConfig, MpvPlayer};
use adapter_ws_client::WsGateway;
use anyhow::Context;
use app::client::ports::ServerEvent;
use app::client::session::{ClientSession, CreateRequest, JoinRequest};
use domain::echo::PlayerEvent;
use domain::media::MediaTitle;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::mpsc;

/// `--server`'s default: `COWATCHER_SERVER` at build time, else localhost.
pub const DEFAULT_SERVER: &str = match option_env!("COWATCHER_SERVER") {
    Some(url) => url,
    None => "ws://127.0.0.1:7878/ws",
};
/// `--passphrase`'s default: `COWATCHER_PASSPHRASE` at build time, if set.
pub const DEFAULT_PASSPHRASE: Option<&str> = option_env!("COWATCHER_PASSPHRASE");

/// Longer than the mpv adapter's 2 s quit timeout, so mpv is reaped and its socket removed.
const PLAYER_EXIT_WAIT: Duration = Duration::from_secs(3);

/// What to do once connected.
pub enum Mode {
    Create(CreateRequest),
    Join(JoinRequest),
}

/// A started session and its two event streams.
pub struct Running {
    pub session: ClientSession<WsGateway, MpvPlayer, MonotonicLocalClock>,
    pub server_events: mpsc::Receiver<ServerEvent>,
    pub player_events: mpsc::Receiver<PlayerEvent>,
}

/// The file stem, cut to the longest title the domain accepts.
///
/// # Errors
///
/// The path has no file name, or the stem cannot be a title (blank).
pub fn title_for(file: &Path) -> anyhow::Result<MediaTitle> {
    let stem = file
        .file_stem()
        .ok_or_else(|| anyhow::anyhow!("--file has no file name"))?
        .to_string_lossy();
    let cut = stem.chars().take(MediaTitle::MAX_CHARS).collect::<String>();
    MediaTitle::parse(&cut).context("cannot make a title from the file name")
}

/// The mpv to start: `mpv` (`mpv.exe` on Windows) in `exe_dir`, the client's
/// own folder, where the Windows zip ships it; otherwise `mpv` on `PATH`.
#[must_use]
pub fn mpv_program(exe_dir: Option<&Path>) -> PathBuf {
    let bundled = format!("mpv{}", std::env::consts::EXE_SUFFIX);
    exe_dir
        .map(|dir| dir.join(bundled))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from("mpv"))
}

/// A connected gateway, before mpv starts and the room is created or joined.
pub struct Connected {
    pub gateway: WsGateway,
    pub server_events: mpsc::Receiver<ServerEvent>,
}

/// Connects and says hello.
///
/// # Errors
///
/// The server can't be reached, refused the passphrase, or broke the handshake.
pub async fn connect(server: &str, passphrase: Option<&str>) -> anyhow::Result<Connected> {
    let (gateway, server_events) = WsGateway::connect(server, passphrase)
        .await
        .with_context(|| format!("connecting to {server}"))?;
    Ok(Connected {
        gateway,
        server_events,
    })
}

/// Connects, starts mpv, and creates or joins ([`connect`] then [`enter`]).
///
/// # Errors
///
/// Connecting, starting mpv, or creating or joining the room failed.
pub async fn start(
    server: &str,
    passphrase: Option<&str>,
    mpv: &MpvConfig,
    mode: Mode,
) -> anyhow::Result<Running> {
    enter(connect(server, passphrase).await?, mpv, mode).await
}

/// Starts mpv, then creates or joins. On failure the player is
/// already dropped and mpv has been given `PLAYER_EXIT_WAIT` to quit.
///
/// # Errors
///
/// Starting mpv, or creating or joining the room, failed.
pub async fn enter(connected: Connected, mpv: &MpvConfig, mode: Mode) -> anyhow::Result<Running> {
    let Connected {
        gateway,
        server_events,
    } = connected;
    tracing::debug!(program = %mpv.program.display(), "starting mpv");
    let (player, mut player_events) = MpvPlayer::start(mpv).await.context("starting mpv")?;

    let clock = MonotonicLocalClock::new();
    let session = match mode {
        Mode::Create(request) => {
            ClientSession::create(gateway, player, clock, SampledFingerprinter, request)
                .await
                .context("creating the room")
        }
        Mode::Join(request) => {
            ClientSession::join(gateway, player, clock, SampledFingerprinter, request)
                .await
                .context("joining the room")
        }
    };
    match session {
        Ok(session) => Ok(Running {
            session,
            server_events,
            player_events,
        }),
        Err(e) => {
            // The failed call dropped the player: let mpv quit and the socket go.
            wait_for_player_exit(&mut player_events).await;
            Err(e)
        }
    }
}

/// Waits (at most `PLAYER_EXIT_WAIT`) for mpv to quit after the player was dropped.
pub async fn wait_for_player_exit(player_events: &mut mpsc::Receiver<PlayerEvent>) {
    let _ = tokio::time::timeout(PLAYER_EXIT_WAIT, async {
        while player_events.recv().await.is_some() {}
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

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
