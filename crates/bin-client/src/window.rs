//! The window's session controller: turns the window's [`UiAction`]s into
//! sessions (one after another) and publishes what the room looks like back
//! to the window.

use crate::event_loop::{self, Ending};
use crate::settings::{self, Settings};
use crate::start::{Connected, Mode, Running, connect, enter, title_for, wait_for_player_exit};
use adapter_player_mpv::MpvConfig;
use adapter_ui_egui::{RoomScreen, Screen, Start, StartFailure, UiAction, UiHandle, notice_text};
use app::client::session::{CreateRequest, JoinRequest, SessionError};
use domain::ids::RoomCode;
use domain::member::DisplayName;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::mpsc;

/// How often the loop ticks (pings and drift correction); the session wants about 1 s.
const TICK: Duration = Duration::from_secs(1);

/// How many window inputs may wait for the loop.
const INPUT_BUFFER: usize = 16;

/// The room request for a start: join with the code, or create titled by the file's name.
fn mode_for(name: DisplayName, join: Option<RoomCode>, file: PathBuf) -> anyhow::Result<Mode> {
    match join {
        Some(code) => Ok(Mode::Join(JoinRequest { code, name, file })),
        None => Ok(Mode::Create(CreateRequest {
            name,
            title: title_for(&file)?,
            file,
        })),
    }
}

/// Shows why a start failed on the setup screen.
/// `connecting` is true when connecting (or the passphrase) failed.
fn show_setup_error(ui: &UiHandle, error: &anyhow::Error, connecting: bool) {
    tracing::warn!("could not start: {error:#}");
    ui.show(Screen::Setup {
        failure: Some(StartFailure {
            message: format!("{error:#}"),
            connecting,
        }),
    });
}

/// Connects, then saves the server and passphrase to `settings_path` (if any).
/// A failed save is only logged. Never log the settings: they hold the passphrase.
async fn connect_and_remember(
    server: String,
    passphrase: Option<String>,
    settings_path: Option<&Path>,
) -> anyhow::Result<Connected> {
    let connected = connect(&server, passphrase.as_deref()).await?;
    if let Some(path) = settings_path {
        let settings = Settings {
            server,
            passphrase: passphrase.unwrap_or_default(),
        };
        if let Err(e) = settings::save(path, &settings) {
            tracing::warn!("could not save the settings: {e:#}");
        }
    }
    Ok(connected)
}

/// The ended screen for how the session ended.
fn ended_screen(outcome: Result<Ending, SessionError>) -> Screen {
    match outcome {
        Ok(Ending::PlayerClosed) => {
            tracing::info!("the player was closed; left the room");
            Screen::Ended {
                message: "The player was closed, so you left the room.".to_owned(),
                failed: false,
            }
        }
        Ok(Ending::Interrupted) => {
            tracing::info!("left the room");
            Screen::Ended {
                message: "You left the room.".to_owned(),
                failed: false,
            }
        }
        Err(e) => {
            tracing::warn!("the session ended: {e}");
            Screen::Ended {
                message: format!("The session ended: {e}"),
                failed: true,
            }
        }
    }
}

/// Drives sessions for the window until it closes (the action channel ends).
///
/// After a connection succeeds, the server and passphrase are saved to
/// `settings_path` (if any); a failed save is only logged.
pub async fn control(
    mut actions: mpsc::UnboundedReceiver<UiAction>,
    ui: UiHandle,
    mpv: MpvConfig,
    settings_path: Option<PathBuf>,
) {
    loop {
        // 1. Wait for a start.
        let start_request = loop {
            match actions.recv().await {
                Some(UiAction::Start(start)) => break start,
                Some(_) => {}
                None => return,
            }
        };
        // 2. Build the mode.
        let Start {
            name,
            join,
            file,
            server,
            passphrase,
        } = start_request;
        let mode = match mode_for(name, join, file) {
            Ok(mode) => mode,
            Err(e) => {
                show_setup_error(&ui, &e, false);
                continue;
            }
        };
        // 3. Connect, remember the connection, then start mpv and enter the room.
        let connected =
            match connect_and_remember(server, passphrase, settings_path.as_deref()).await {
                Ok(connected) => connected,
                Err(e) => {
                    show_setup_error(&ui, &e, true);
                    continue;
                }
            };
        let mut running = match enter(connected, &mpv, mode).await {
            Ok(running) => running,
            Err(e) => {
                show_setup_error(&ui, &e, false);
                continue;
            }
        };
        // 4. Run the session.
        let mut status: Option<String> = None;
        let (inputs_tx, mut inputs_rx) = mpsc::channel(INPUT_BUFFER);
        let mut window_closed = false;
        ui.show(Screen::Room(RoomScreen::new(
            running.session.view(),
            running.session.is_online(),
            running.session.room_position(),
            running.session.active_is_local(),
            None,
        )));
        let outcome = event_loop::run(
            &mut running.session,
            &mut running.server_events,
            &mut running.player_events,
            &mut inputs_rx,
            TICK,
            async {
                loop {
                    match actions.recv().await {
                        Some(UiAction::Input(input)) => {
                            let _ = inputs_tx.send(input).await;
                        }
                        Some(UiAction::Leave) => return,
                        Some(UiAction::Start(_)) => {}
                        None => {
                            window_closed = true;
                            return;
                        }
                    }
                }
            },
            |session, notice| {
                if let Some(text) = notice.as_ref().and_then(notice_text) {
                    status = Some(text);
                }
                ui.show(Screen::Room(RoomScreen::new(
                    session.view(),
                    session.is_online(),
                    session.room_position(),
                    session.active_is_local(),
                    status.clone(),
                )));
            },
        )
        .await;
        // 5. End the session.
        let ended = ended_screen(outcome);
        let Running {
            session,
            mut player_events,
            ..
        } = running;
        session.leave().await;
        wait_for_player_exit(&mut player_events).await;
        if window_closed {
            return;
        }
        ui.show(ended);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use app::client::ports::PlayerError;
    use domain::media::MediaTitle;

    fn start(join: Option<&str>) -> Start {
        Start {
            name: DisplayName::parse("Ana").unwrap(),
            join: join.map(|code| RoomCode::parse(code).unwrap()),
            file: PathBuf::from("/m/My Film.mkv"),
            server: "ws://h/ws".into(),
            passphrase: None,
        }
    }

    fn mode(start: Start) -> anyhow::Result<Mode> {
        mode_for(start.name, start.join, start.file)
    }

    #[test]
    fn a_create_titles_the_room_by_the_file_stem() {
        let Mode::Create(request) = mode(start(None)).unwrap() else {
            panic!("expected Create");
        };
        assert_eq!(request.title, MediaTitle::parse("My Film").unwrap());
        assert_eq!(request.file, PathBuf::from("/m/My Film.mkv"));
    }

    #[test]
    fn ended_screen_says_whether_the_session_failed() {
        let rows = [
            (
                Ok(Ending::PlayerClosed),
                "The player was closed, so you left the room.",
                false,
            ),
            (Ok(Ending::Interrupted), "You left the room.", false),
            (
                Err(SessionError::Player(PlayerError::Exited)),
                "The session ended: the player has exited",
                true,
            ),
        ];
        for (outcome, message, failed) in rows {
            assert_eq!(
                ended_screen(outcome),
                Screen::Ended {
                    message: message.to_owned(),
                    failed,
                }
            );
        }
    }

    #[test]
    fn a_join_keeps_the_code() {
        let Mode::Join(request) = mode(start(Some("k7q-2xm"))).unwrap() else {
            panic!("expected Join");
        };
        assert_eq!(request.code.as_str(), "K7Q2XM");
        assert_eq!(request.name.as_str(), "Ana");
    }
}
